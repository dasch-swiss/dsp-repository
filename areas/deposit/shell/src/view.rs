//! Hand-written HTML document shell. Composes a page's content with the global
//! header, footer and `<head>`.

use std::borrow::Cow;

use maud::{html, Markup, DOCTYPE};

use crate::apps::{editor_path, VRE_BRIDGE};
use crate::components;

/// Who a page is rendered for, when anyone is signed in.
///
/// A named type rather than a second `Option<&str>` beside `traceparent`: two
/// adjacent `Option<&str>` arguments are silently interchangeable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewer<'a> {
    /// The signed-in user's display name. Never the address — the header is on
    /// every page and in every screenshot of one.
    pub name: &'a str,
    pub menu: Menu,
    /// The request path, without the query; the header uses it only for `aria-current`.
    pub path: &'a str,
    /// Whether the header carries the quiet link to the VRE bridge. A link, not a right: the
    /// bridge decides who may see its pages.
    pub bridge_link: bool,
}

/// Who a VRE bridge page is rendered for: the bridge's own header (`/vre-bridge`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BridgeViewer<'a> {
    /// The signed-in user's display name, never the address.
    pub name: &'a str,
    /// The request path, without the query; the header uses it only for `aria-current`.
    pub path: &'a str,
    /// The bridge's navigation, `(label, href)` in display order; the bridge passes its own, so
    /// this crate names no bridge route but its home. Empty renders no `<nav>`.
    pub nav: &'a [(&'a str, &'a str)],
    /// Whether the header carries the quiet link to the metadata editor.
    pub editor_link: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuRole {
    Depositor,
    Rdu,
    Staff,
}

/// The header navigation, by role. A depositor is never shown an RDU-only
/// destination, so the variant decides which links exist at all.
///
/// RDU's review-queue item carries the count of pending submissions; an unreadable
/// count (`None`) is shown without a number, never as zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Depositor,
    Rdu { pending_reviews: Option<usize> },
    Staff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Home {
    pub href: &'static str,
    pub label: &'static str,
}

impl Home {
    pub const PROJECTS: Home = Home {
        href: editor_path!("/projects"),
        label: "Go to your projects",
    };
    pub const START: Home = Home { href: "/", label: "Go to the start page" };
    pub const BRIDGE: Home = Home { href: VRE_BRIDGE, label: "Go to the VRE Bridge" };
}

impl Menu {
    /// The menu for a viewer, decided here once for every capability.
    ///
    /// `pending_reviews` is awaited only for RDU, so no other role's page costs a
    /// count query; a failed read is logged and never fails the page.
    pub async fn for_role<E: std::fmt::Display>(
        role: MenuRole,
        pending_reviews: impl std::future::Future<Output = Result<usize, E>>,
    ) -> Menu {
        match role {
            MenuRole::Depositor => Menu::Depositor,
            MenuRole::Staff => Menu::Staff,
            MenuRole::Rdu => {
                let pending_reviews = match pending_reviews.await {
                    Ok(count) => Some(count),
                    Err(error) => {
                        tracing::warn!(error = %error, "the review-queue count could not be read; rendering the header without it");
                        None
                    }
                };
                Menu::Rdu { pending_reviews }
            }
        }
    }

    /// The menu's `(label, href)` list, in display order.
    pub fn items(self) -> Vec<(Cow<'static, str>, &'static str)> {
        let projects = (Cow::Borrowed("Projects"), editor_path!("/projects"));
        match self {
            Menu::Depositor => vec![projects],
            Menu::Rdu { pending_reviews } => vec![
                projects,
                (
                    match pending_reviews {
                        Some(n) => Cow::Owned(format!("Review queue ({n})")),
                        None => Cow::Borrowed("Review queue"),
                    },
                    editor_path!("/review"),
                ),
                (Cow::Borrowed("Approved records"), editor_path!("/approved")),
                (Cow::Borrowed("Accounts"), editor_path!("/depositors")),
            ],
            Menu::Staff => vec![],
        }
    }

    #[must_use]
    pub fn home(self) -> Home {
        match self {
            Menu::Depositor | Menu::Rdu { .. } => Home::PROJECTS,
            Menu::Staff => Home::BRIDGE,
        }
    }
}

/// The `<head>`. No analytics script: the editor is authenticated and its
/// observability is OTel plus the first-party telemetry beacon.
fn head(title: &str, traceparent: Option<&str>, css_href: &str) -> Markup {
    html! {
        head {
            meta charset="utf-8";
            meta name="viewport" content="width=device-width, initial-scale=1";
            @if let Some(tp) = traceparent {
                meta name="traceparent" content=(tp);
            }
            // Google Fonts: Lora (display), Lato (body) and JetBrains Mono (shortcodes and codes) for the design tokens.
            link rel="preconnect" href="https://fonts.googleapis.com";
            link rel="preconnect" href="https://fonts.gstatic.com" crossorigin="";
            link
                rel="stylesheet"
                href="https://fonts.googleapis.com/css2?family=Lato:ital,wght@0,300;0,400;0,700;1,400&family=Lora:ital,wght@0,400;0,600;0,700;1,400&family=JetBrains+Mono:wght@400;600&display=swap";
            link rel="stylesheet" href=(css_href);
            title { (title) }
        }
    }
}

/// The editor's document: `<head>` plus the body shell with the editor's header and footer.
///
/// Callers add the " — DaSCH Metadata Editor" suffix to `title` themselves, so
/// a page can opt out. `css_href` is resolved once at startup, unhashed in dev
/// and content-hashed in release. `viewer` is `None` on every page reachable
/// without a session, which keeps the sign-out control off the login screens.
pub fn page(
    title: &str,
    traceparent: Option<&str>,
    css_href: &str,
    viewer: Option<Viewer<'_>>,
    content: Markup,
) -> Markup {
    document(
        title,
        traceparent,
        css_href,
        components::header(viewer),
        content,
        components::footer(),
    )
}

/// The VRE bridge's document: the same `<head>`, skip link and `main` as [`page`], with the
/// bridge's own header and the minimal footer. Callers add " — DaSCH VRE Bridge" to `title`.
pub fn bridge_page(
    title: &str,
    traceparent: Option<&str>,
    css_href: &str,
    viewer: Option<BridgeViewer<'_>>,
    content: Markup,
) -> Markup {
    document(
        title,
        traceparent,
        css_href,
        components::bridge_header(viewer),
        content,
        components::minimal_footer(),
    )
}

/// The one document both products render through; only the header and footer differ.
fn document(
    title: &str,
    traceparent: Option<&str>,
    css_href: &str,
    header: Markup,
    content: Markup,
    footer: Markup,
) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            (head(title, traceparent, css_href))
            body class="font-body" {
                // First in the body and outside the flex column, so hiding it leaves the
                // column's `gap-4` untouched.
                a   href="#main"
                    class="sr-only focus:not-sr-only focus:absolute focus:top-2 focus:left-2 focus:z-50 focus:bg-white focus:px-3 focus:py-2 focus:font-bold focus:shadow-xs focus:outline-2 focus:outline-primary-600"
                { "Skip to content" }
                div class="bg-neutral-50 min-h-screen flex flex-col gap-4" {
                    (header)
                    main id="main" class="flex-1 max-w-[1536px] mx-auto px-4 w-full" { (content) }
                    (footer)
                }
                script type="module" src="/vendor/datastar.js" {}
                script type="module" src="/telemetry.js" {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use maud::html;

    use super::*;

    const DEPOSITOR: Viewer<'static> = Viewer {
        name: "A Depositor",
        menu: Menu::Depositor,
        path: "/editor/projects",
        bridge_link: false,
    };

    const BRIDGE_NAV: &[(&str, &str)] = &[("Status", "/vre-bridge")];

    const MEMBER: BridgeViewer<'static> = BridgeViewer {
        name: "A Member",
        path: "/vre-bridge",
        nav: BRIDGE_NAV,
        editor_link: false,
    };

    /// The editor's and the bridge's document over the same arguments, signed out: whatever one
    /// document function renders, both carry.
    fn both(title: &str, traceparent: Option<&str>, css_href: &str, content: &Markup) -> [String; 2] {
        [
            page(title, traceparent, css_href, None, content.clone()).into_string(),
            bridge_page(title, traceparent, css_href, None, content.clone()).into_string(),
        ]
    }

    #[test]
    fn renders_doctype_html_head_and_body_shell() {
        let content = html! {
            p { "content" }
        };
        for out in both("My Title", None, "/assets/app.css", &content) {
            assert!(out.starts_with("<!DOCTYPE html><html lang=\"en\">"), "{out}");
            assert!(out.contains("<title>My Title</title>"), "{out}");
            assert!(out.contains(r#"<link rel="stylesheet" href="/assets/app.css">"#), "{out}");
            assert!(out.contains(r#"<body class="font-body">"#), "{out}");
            assert!(out.contains("<p>content</p>"), "{out}");
        }
    }

    #[test]
    fn wraps_content_in_main_between_header_and_footer() {
        let content = html! {
            p { "content" }
        };
        let [editor, bridge] = both("t", None, "/assets/app.css", &content);
        for (out, product) in [(editor, "DaSCH Metadata Editor"), (bridge, "DaSCH VRE Bridge")] {
            let header_at = out.find(product).expect("header renders");
            let main_at = out.find("<main").expect("main renders");
            let footer_at = out.find("<footer").expect("footer renders");
            assert!(header_at < main_at && main_at < footer_at, "{out}");
        }
    }

    #[test]
    fn one_banner_header_follows_a_skip_link_that_targets_main() {
        let pages = [
            page("t", None, "/assets/app.css", None, html! {}),
            page("t", None, "/assets/app.css", Some(DEPOSITOR), html! {}),
            bridge_page("t", None, "/assets/app.css", None, html! {}),
            bridge_page("t", None, "/assets/app.css", Some(MEMBER), html! {}),
        ];
        for out in pages.map(Markup::into_string) {
            assert_eq!(out.matches("<header").count(), 1, "{out}");
            let body = &out[out.find("<body").expect("body renders")..];
            let first_link = body.find("<a").expect("a link renders");
            assert!(body[first_link..].starts_with(r##"<a href="#main""##), "{out}");
            assert!(first_link < body.find("<header").expect("header renders"), "{out}");
            assert_eq!(out.matches(r#"id="main""#).count(), 1, "{out}");
            assert!(out.contains(r#"<main id="main""#), "{out}");
        }
    }

    #[test]
    fn emits_traceparent_meta_only_when_present() {
        for with in both("t", Some("00-abc-def-01"), "/assets/app.css", &html! {}) {
            assert!(with.contains(r#"<meta name="traceparent" content="00-abc-def-01">"#), "{with}");
        }
        for without in both("t", None, "/assets/app.css", &html! {}) {
            assert!(!without.contains("traceparent"), "{without}");
        }
    }

    #[test]
    fn uses_the_href_it_is_given_so_the_hashed_stylesheet_is_not_bypassed() {
        // The release stylesheet is content-hashed and discovered at startup; a
        // hardcoded /assets/app.css here would serve a 404 in production.
        for out in both("t", None, "/assets/app.1a2b3c4d.css", &html! {}) {
            assert!(out.contains(r#"href="/assets/app.1a2b3c4d.css""#), "{out}");
            assert!(!out.contains(r#"href="/assets/app.css""#), "{out}");
        }
    }

    #[test]
    fn loads_datastar_and_the_telemetry_beacon_as_modules() {
        // Both are vendored, so the paths are local; `type="module"` matters
        // because telemetry.js imports web-vitals relatively.
        for out in both("t", None, "/assets/app.css", &html! {}) {
            assert!(out.contains(r#"<script type="module" src="/vendor/datastar.js">"#), "{out}");
            assert!(out.contains(r#"<script type="module" src="/telemetry.js">"#), "{out}");
        }
    }

    #[test]
    fn the_shell_carries_the_viewer_into_the_header() {
        let signed_in = page("t", None, "/assets/app.css", Some(DEPOSITOR), html! {}).into_string();
        assert!(signed_in.contains("A Depositor"), "{signed_in}");
        assert!(signed_in.contains("/logout"), "{signed_in}");
        let member = bridge_page("t", None, "/assets/app.css", Some(MEMBER), html! {}).into_string();
        assert!(member.contains("A Member"), "{member}");
        assert!(member.contains("/logout"), "{member}");

        for anonymous in both("t", None, "/assets/app.css", &html! {}) {
            assert!(!anonymous.contains("/logout"), "{anonymous}");
        }
    }

    #[test]
    fn the_two_nav_landmarks_are_told_apart_by_name() {
        let out = page("t", None, "/assets/app.css", Some(DEPOSITOR), html! {}).into_string();
        let navs: Vec<&str> = out.split("<nav").skip(1).collect();
        assert_eq!(navs.len(), 2, "{out}");
        let labels: Vec<&str> = navs
            .iter()
            .map(|nav| {
                let tag = &nav[..nav.find('>').expect("nav tag closes")];
                let after = tag
                    .split(r#"aria-label=""#)
                    .nth(1)
                    .unwrap_or_else(|| panic!("nav without aria-label: {tag}"));
                &after[..after.find('"').expect("label closes")]
            })
            .collect();
        assert_ne!(labels[0], labels[1], "{out}");
    }

    #[test]
    fn test_bridge_page_has_the_bridge_header_the_minimal_footer_and_at_most_one_nav() {
        let out = bridge_page("t", None, "/assets/app.css", Some(MEMBER), html! {}).into_string();
        assert!(out.contains("DaSCH VRE Bridge"), "{out}");
        assert!(!out.contains("DaSCH Metadata Editor"), "{out}");
        assert_eq!(out.matches("<nav").count(), 1, "{out}");
        assert!(out.contains("Legal Notice"), "{out}");
        let no_nav = BridgeViewer { nav: &[], ..MEMBER };
        let out = bridge_page("t", None, "/assets/app.css", Some(no_nav), html! {}).into_string();
        assert!(!out.contains("<nav"), "{out}");
    }

    #[test]
    fn test_page_keeps_the_editors_header_and_footer() {
        let out = page("t", None, "/assets/app.css", Some(DEPOSITOR), html! {}).into_string();
        assert!(out.contains("DaSCH Metadata Editor"), "{out}");
        assert!(!out.contains("DaSCH VRE Bridge"), "{out}");
        assert!(out.contains(r#"<nav aria-label="Legal""#), "{out}");
    }

    #[test]
    fn test_menu_home_is_the_bridge_for_staff_and_projects_otherwise() {
        assert_eq!(Menu::Staff.home(), Home::BRIDGE);
        assert_eq!(Home::BRIDGE.href, "/vre-bridge");
        assert_eq!(Home::BRIDGE.label, "Go to the VRE Bridge");
        assert_eq!(Menu::Depositor.home(), Home::PROJECTS);
        assert_eq!(Menu::Rdu { pending_reviews: None }.home(), Home::PROJECTS);
    }

    #[test]
    fn escapes_the_title() {
        for out in both("<script>alert(1)</script>", None, "/assets/app.css", &html! {}) {
            assert!(!out.contains("<script>alert(1)</script>"), "{out}");
            assert!(out.contains("&lt;script&gt;"), "{out}");
        }
    }
}
