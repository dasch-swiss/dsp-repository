//! A project's chrome theme as the presenter serves it: validated once when
//! the project is loaded after its build, its stylesheet composed into the
//! `project` cascade layer, its logo sanitised. A changed theme takes effect
//! on the project's next build.

use axum::body::Bytes;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use datei_ports::Shortcode;
use datei_web::chrome_theme::{self, ValidTheme};
use datei_web::ir::readonly::{ReadDb, ReadModel};
use datei_web::ir::IrDb;
use datei_web::output::bundled_fonts;
use datei_web::presenter::project_root::ProjectRoot;
use datei_web::presenter::theme::LoadedTheme;
use datei_web::presenter::PROJECT_LAYER;
use sha2::{Digest, Sha256};

use super::statics::ASSET_CSP;

/// A project's validated theme, ready to serve: `theme.css`, the logo, and what its pages link.
pub(crate) struct ServedTheme {
    /// `theme.css`: the token overrides and the theme's CSS, in the
    /// `project` layer.
    css: Bytes,
    /// The opaque tag of `css`'s ETag, its digest quoted; sent weak (`W/`), since a compressing
    /// host changes the bytes but not the stylesheet.
    tag: String,
    /// The digest prefix a page links `theme.css` with as `?v=`.
    version: String,
    logo: Option<Bytes>,
    pub(crate) page: LoadedTheme,
}

/// The theme `key` stores, validated, with each report logged; `None` when
/// it stores none, or one that does not parse.
pub(crate) async fn load(db: &ReadModel, key: &Shortcode, root: &ProjectRoot) -> Option<ServedTheme> {
    let stored = match db.with_read_conn(IrDb::get_theme_toml_in_conn).await {
        Ok(stored) => stored?,
        Err(e) => {
            tracing::warn!(project_id = %key, error = %e, "project stays with the default chrome");
            return None;
        }
    };
    let table: toml::Table = match toml::from_str(&stored) {
        Ok(table) => table,
        Err(e) => {
            tracing::warn!(project_id = %key, error = %e, "stored theme does not parse; project stays with the default chrome");
            return None;
        }
    };
    let (valid, reports) = chrome_theme::validate(&table);
    for report in reports {
        if report.is_break() {
            tracing::warn!(project_id = %key, "theme: {report}");
        } else {
            tracing::info!(project_id = %key, "theme: {report}");
        }
    }
    Some(compose(valid, root))
}

fn compose(valid: ValidTheme, root: &ProjectRoot) -> ServedTheme {
    let mut css = format!("@layer {PROJECT_LAYER} {{\n:root {{\n");
    for (name, value) in &valid.tokens {
        css.push_str(&format!("  --datei-{name}: {value};\n"));
    }
    css.push_str("}\n");
    if let Some(theme_css) = &valid.css {
        css.push_str(theme_css);
        css.push('\n');
    }
    css.push_str("}\n");
    let digest: String = Sha256::digest(css.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let mut stylesheets: Vec<String> = valid
        .fonts
        .iter()
        .map(|family| {
            bundled_fonts::stylesheet_href(family, &root.base().statics())
                .expect("validation keeps only bundled families")
        })
        .collect();
    // The digest in the URL lets the browser keep the stylesheet: a changed
    // theme is read at the next start, under a new digest.
    let version = digest[..16].to_string();
    stylesheets.push(format!("{}?v={version}", root.theme_css()));
    let logo = valid.logo_svg.map(Bytes::from);
    ServedTheme {
        css: Bytes::from(css),
        tag: format!("\"{digest}\""),
        version,
        page: LoadedTheme { home_url: valid.home_url, stylesheets, logo: logo.is_some() },
        logo,
    }
}

/// `theme.css`, or 304 when the request already holds it: an
/// `If-None-Match` naming its ETag, weakly compared as for a GET, or `*`.
/// Requested with the current digest as `v` (the page's link), it is
/// `immutable`; with another or none (a page from before a rebuild),
/// `no-cache`.
pub(crate) fn stylesheet(theme: &ServedTheme, v: Option<&str>, request: &HeaderMap) -> Response {
    let etag = format!("W/{}", theme.tag);
    let cache_control = if v == Some(theme.version.as_str()) {
        bundled_fonts::CACHE_CONTROL
    } else {
        "no-cache"
    };
    let headers = [
        (header::CONTENT_TYPE, "text/css; charset=utf-8"),
        (header::ETAG, etag.as_str()),
        (header::CACHE_CONTROL, cache_control),
    ];
    let held = request
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|tags| {
            tags.split(',')
                .map(str::trim)
                .any(|tag| tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == theme.tag)
        });
    if held {
        (StatusCode::NOT_MODIFIED, headers).into_response()
    } else {
        (headers, theme.css.clone()).into_response()
    }
}

/// The sanitised logo; `None` when the theme has none.
pub(crate) fn logo(theme: &ServedTheme) -> Option<Response> {
    let svg = theme.logo.as_ref()?;
    Some(
        (
            [
                (header::CONTENT_TYPE, "image/svg+xml"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CONTENT_SECURITY_POLICY, ASSET_CSP),
            ],
            svg.clone(),
        )
            .into_response(),
    )
}
