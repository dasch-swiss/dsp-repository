//! `{base}/_static/`: a fixed table of the chrome stylesheet, the Datastar client, every bundled
//! font and the image viewer's files, each with `nosniff` and the asset policy; nothing else, and
//! no path escapes it.

use datei_server_testing::Names;
use datei_web::output::bundled_fonts;
use sha2::{Digest, Sha256};

use crate::support::{fixture_router, get};

const ASSET_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";

/// CPE's `public/vendor/datastar.js` (Datastar 1.0.2), as its vendor README records it.
const DATASTAR_SHA256: &str = "2837d87acf6ee0ba8e4e63765926c25a98d63883b02f88be194a86b81d3fd24a";

#[tokio::test(flavor = "multi_thread")]
async fn every_static_file_and_every_bundled_font_is_served_with_nosniff_and_the_asset_policy() {
    let (_dir, router) = fixture_router(&["0001"], &[], Names::default()).await;
    let mut immutable = Vec::new();
    for family in ["Jost", "Junicode", "Roboto Mono"] {
        let href = bundled_fonts::stylesheet_href(family, "/datei/_static").expect("a bundled family");
        let (status, _, css) = get(&router, &href).await;
        assert_eq!(status, 200, "{href}");
        let css = String::from_utf8(css).unwrap();
        let faces: Vec<&str> = css
            .match_indices("url(\"")
            .map(|(i, _)| &css[i + 5..])
            .map(|s| &s[..s.find('"').unwrap()])
            .collect();
        assert!(!faces.is_empty(), "{family} has faces");
        immutable.push(href);
        immutable.extend(faces.into_iter().map(str::to_string));
    }
    assert!(immutable.iter().any(|f| f.contains("/fonts/jost-")), "Jost is served");
    for uri in &immutable {
        let (status, headers, _) = get(&router, uri).await;
        assert_eq!(status, 200, "{uri}");
        assert_eq!(headers["cache-control"], bundled_fonts::CACHE_CONTROL, "{uri}");
        assert_eq!(headers["x-content-type-options"], "nosniff", "{uri}");
        assert_eq!(headers["content-security-policy"], ASSET_CSP, "{uri}");
    }
    for uri in [
        "/datei/_static/style.css",
        "/datei/_static/datastar.js",
        "/datei/_static/image-viewer/image-viewer.js",
        "/datei/_static/image-viewer/vendor/openseadragon.min.js",
        "/datei/_static/image-viewer/vendor/images/home_rest.png",
    ] {
        let (status, headers, _) = get(&router, uri).await;
        assert_eq!(status, 200, "{uri}");
        assert!(headers.get("cache-control").is_none(), "{uri} is not cached as immutable");
        assert_eq!(headers["x-content-type-options"], "nosniff", "{uri}");
        assert_eq!(headers["content-security-policy"], ASSET_CSP, "{uri}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_datastar_client_is_cpes_vendored_file() {
    let (_dir, router) = fixture_router(&["0001"], &[], Names::default()).await;
    let (_, _, body) = get(&router, "/datei/_static/datastar.js").await;
    assert_eq!(format!("{:x}", Sha256::digest(&body)), DATASTAR_SHA256);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_image_viewer_files_are_the_shared_crates_with_their_content_types() {
    let (_dir, router) = fixture_router(&["0001"], &[], Names::default()).await;
    for (file, content_type) in [
        ("image-viewer.js", "text/javascript; charset=utf-8"),
        ("vendor/openseadragon.min.js", "text/javascript; charset=utf-8"),
        ("vendor/images/home_rest.png", "image/png"),
    ] {
        let asset = shared_image_viewer::asset(file).expect("a file of the viewer");
        let (status, headers, body) = get(&router, &format!("/datei/_static/image-viewer/{file}")).await;
        assert_eq!(status, 200, "{file}");
        assert_eq!(headers["content-type"], content_type, "{file}");
        assert_eq!(body, asset.bytes, "{file}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_escaping_static_or_a_project_is_refused_and_never_echoed() {
    let (_dir, router) = fixture_router(&["0001"], &[], Names::default()).await;
    for uri in [
        "/datei/_static/..%2fstyle.css",
        "/datei/_static/fonts/..%2f..%2fstyle.css",
        "/datei/_static/fonts/%2e%2e/%2e%2e/style.css",
        "/datei/_static/%252e%252e%252fstyle.css",
        "/datei/_static/fonts/..%252f..%252fCargo.toml",
        "/datei/_static/image-viewer/..%2fstyle.css",
        "/datei/_static/image-viewer/vendor/..%2f..%2fstyle.css",
        "/datei/_static/image-viewer/%2e%2e/datastar.js",
        "/datei/_static/image-viewer/./image-viewer.js",
        "/datei/_static/image-viewer/vendor//openseadragon.min.js",
        "/datei/_static/image-viewer/",
        "/datei/_static/image-viewer/no-such-file.js",
        "/datei/_static",
        "/datei/_static/",
        "/datei/_static/0001/main",
        "/datei/_static/a/b/c/d/e/f",
        "/datei/0001/..%2f_static%2fstyle.css",
        "/datei/0001/%2e%2e%2f%2e%2e%2fetc%2fpasswd/css",
        "/datei/0001/main/chunk/..%2f..%2f1",
        "/datei/0001/main/chunk/%FF..",
        "/datei/0001/%FF%2e%2e",
    ] {
        let (status, _, body) = get(&router, uri).await;
        assert_eq!(status, 404, "{uri}");
        let body = String::from_utf8_lossy(&body);
        assert!(
            !body.contains("..") && !body.contains("passwd") && !body.contains("style.css"),
            "{uri} echoed: {body}"
        );
    }
}
