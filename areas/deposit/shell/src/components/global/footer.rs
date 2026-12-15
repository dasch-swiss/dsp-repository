use maud::{html, Markup};

/// Legal links every DaSCH service carries; the legal minimum for an
/// authenticated tool.
const LEGAL_LINKS: [(&str, &str); 3] = [
    ("Legal Notice", "https://dasch.swiss/legal-notice"),
    ("Privacy Policy", "https://dasch.swiss/privacy-policy"),
    ("Impressum", "https://dasch.swiss/impressum"),
];

/// Set by `editor-docker-publish.yml` at compile time; other builds read `dev`.
const VERSION: &str = match option_env!("DEPOSIT_VERSION") {
    Some(version) => version,
    None => "dev",
};

/// The global footer: a slim row of legal links and the version.
///
/// Plain anchors inheriting `text-gray-300` rather than the Mosaic `link` tile:
/// the tile's `text-primary-600` measures 2.35:1 against `bg-slate-800`, below
/// WCAG 2.1 AA's 4.5:1; the inherited grey is 9.93:1.
pub fn footer() -> Markup {
    html! {
        footer class="bg-slate-800 text-gray-300 py-6" {
            nav aria-label="Legal"
                class="flex flex-wrap justify-center gap-6 max-w-[1536px] mx-auto px-4 text-sm"
            {
                @for (label, href) in LEGAL_LINKS {
                    a   class="hover:text-white transition-colors"
                        href=(href)
                        target="_blank"
                        rel="noopener noreferrer"
                    { (label) }
                }
            }
            p class="mt-3 text-center text-xs" { "Version " (VERSION) }
        }
    }
}

/// The VRE bridge's footer: one light row, the legal links on the left and the version on the
/// right. No `<nav>`, so the bridge's navigation is its document's only one.
pub fn minimal_footer() -> Markup {
    html! {
        footer class="border-t border-neutral-200 text-neutral-600 text-xs" {
            div class="flex flex-wrap gap-5 py-4 max-w-[1536px] mx-auto px-4 w-full" {
                @for (label, href) in LEGAL_LINKS {
                    a   class="hover:text-neutral-900"
                        href=(href)
                        target="_blank"
                        rel="noopener noreferrer"
                    { (label) }
                }
                span class="ml-auto" { "Version " (VERSION) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_every_legal_link() {
        let out = footer().into_string();
        for (label, href) in LEGAL_LINKS {
            assert!(out.contains(href), "missing {href} in {out}");
            assert!(out.contains(label), "missing {label} in {out}");
        }
    }

    #[test]
    fn shows_the_build_version() {
        let out = footer().into_string();
        assert!(out.contains(&format!("Version {VERSION}")), "{out}");
    }

    #[test]
    fn external_links_do_not_leak_the_opener() {
        // Every link leaves the app; the opened page must not reach window.opener.
        let out = footer().into_string();
        assert_eq!(out.matches(r#"rel="noopener noreferrer""#).count(), LEGAL_LINKS.len(), "{out}");
        assert_eq!(out.matches(r#"target="_blank""#).count(), LEGAL_LINKS.len(), "{out}");
    }

    #[test]
    fn test_minimal_footer_has_the_legal_links_and_the_version_and_no_nav() {
        let out = minimal_footer().into_string();
        for (label, href) in LEGAL_LINKS {
            assert!(out.contains(href), "missing {href} in {out}");
            assert!(out.contains(label), "missing {label} in {out}");
        }
        assert_eq!(out.matches(r#"rel="noopener noreferrer""#).count(), LEGAL_LINKS.len(), "{out}");
        assert!(out.contains(&format!("Version {VERSION}")), "{out}");
        assert!(!out.contains("<nav"), "{out}");
    }
}
