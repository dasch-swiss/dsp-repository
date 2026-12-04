//! Render-time `<head>` fragment for adopted web-fonts injection.
//!
//! Emits one `<link rel="stylesheet" href="…">` per adopted family that
//! has a stylesheet link in the catalog: a bundled family links the host
//! server's `{prefix}/fonts/…` stylesheet, a CDN family its catalog
//! `href`. A name without a link is skipped — a missing font is a
//! browser fallback, not a rendering failure.
//!
//! Splice the returned [`Markup`] into the preview `<head>`
//! immediately BEFORE the view stylesheet link so the font stylesheets
//! resolve before the view CSS applies `font-family` rules.

use maud::{html, Markup};

use crate::output::available_fonts_catalog::stylesheet_link;

/// Build the font `<head>` fragment for a project's adopted fonts list.
/// `prefix` is the URL prefix the host server serves bundled fonts under
/// (`{prefix}/fonts/{file}`).
pub fn render_font_head(fonts: &[String], prefix: &str) -> Markup {
    html! {
        @for href in fonts.iter().filter_map(|f| stylesheet_link(f, prefix)) {
            link rel="stylesheet" href=(href);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(fonts: &[&str], prefix: &str) -> String {
        let owned: Vec<String> = fonts.iter().map(|s| s.to_string()).collect();
        render_font_head(&owned, prefix).into_string()
    }

    fn links(out: &str) -> usize {
        out.matches("rel=\"stylesheet\"").count()
    }

    #[test]
    fn empty_list_produces_empty_head() {
        assert_eq!(render(&[], ""), "");
    }

    #[test]
    fn bundled_family_links_its_stylesheet_under_the_prefix() {
        let out = render(&["Junicode"], "/edition/base");
        let href = out.split("href=\"").nth(1).and_then(|r| r.split('"').next()).expect("an href");
        let file = href.strip_prefix("/edition/base/fonts/junicode.").expect("under the prefix");
        let hash = file.strip_suffix(".css").expect("a css file");
        assert_eq!(hash.len(), 8);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()), "{hash}");
        assert_eq!(links(&out), 1);
    }

    #[test]
    fn cdn_family_links_its_catalog_href() {
        let out = render(&["EB Garamond"], "/p");
        assert!(
            out.contains("https://fonts.googleapis.com/css2?family=EB+Garamond"),
            "expected EB Garamond link, got: {out}"
        );
        assert_eq!(links(&out), 1);
    }

    #[test]
    fn mixed_adoption_emits_one_link_each() {
        let out = render(&["Junicode", "EB Garamond"], "/p");
        assert_eq!(links(&out), 2, "{out}");
        assert!(out.contains("/p/fonts/junicode."), "{out}");
        assert!(out.contains("fonts.googleapis.com"), "{out}");
    }

    #[test]
    fn uncataloged_family_emits_nothing() {
        let out = render(&["EB Garamond", "DefinitelyNotAFontName123"], "");
        assert_eq!(links(&out), 1, "{out}");
        assert!(!out.contains("DefinitelyNotAFontName123"), "{out}");
    }
}
