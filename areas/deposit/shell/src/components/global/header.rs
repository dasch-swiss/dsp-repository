use maud::{html, Markup};
use mosaic_tiles::button::{button, ButtonSize, ButtonType, ButtonVariant};

use crate::apps::{editor_path, VRE_BRIDGE};
use crate::view::{BridgeViewer, Viewer};

/// The quiet cross-link between the two products' headers.
const QUIET_LINK: &str = "text-sm text-neutral-600 hover:text-neutral-900 hover:underline";

/// The global header, the page's banner landmark: logo and service name linking home, plus the
/// signed-in identity, the sign-out control and the viewer's menu when there is a session.
///
/// The DOM order (logo, title, menu, user block) is the tab order and the visual
/// order at every width; below `md` the menu wraps onto its own row.
///
/// Sign-out is a `<form method="post">`, not a link: a `GET /logout` is a
/// state-changing GET, which the `Sec-Fetch-Site` CSRF control cannot protect
/// since navigations are exempt, so any page could log a user out with an
/// `<img src>`. The name is shown, never the address: the header is on every
/// page and in every screenshot.
pub fn header(viewer: Option<Viewer<'_>>) -> Markup {
    html! {
        header class="bg-white border-b border-neutral-200" {
            div class="flex flex-wrap items-center gap-x-4 gap-y-1 py-2 max-w-[1536px] mx-auto px-4 w-full"
            {
                a href="/" aria-label="DaSCH Metadata Editor home" {
                    img src="/logo.svg" class="inline h-8 w-8 mr-2" alt="DaSCH logo";
                }

                div {
                    a   class="inline-flex items-center font-display font-semibold text-lg text-neutral-900"
                        href="/"
                    { "DaSCH Metadata Editor" }
                }

                @if let Some(viewer) = viewer {
                    @let items = viewer.menu.items();
                    @if !items.is_empty() {
                        nav aria-label="Main" class="w-full md:w-auto" {
                            ul class="flex flex-wrap gap-1" {
                                @for (label, href) in items {
                                    li {
                                        // No radius while the bottom border exists: it would end in bent tips.
                                        // The border is on every item, transparent unless current, so heights match.
                                        a   href=(href)
                                            class="inline-block px-3 py-1.5 text-sm font-bold text-neutral-700 border-b-2 border-transparent hover:bg-neutral-100 hover:text-neutral-900 aria-[current=page]:bg-primary-50 aria-[current=page]:text-primary-700 aria-[current=page]:border-primary-600"
                                            aria-current=[is_current(href, viewer.path).then_some("page")]
                                        { (label) }
                                    }
                                }
                            }
                        }
                    }
                    div class="flex items-center gap-3 md:ml-auto" {
                        @if viewer.bridge_link {
                            a   href=(VRE_BRIDGE)
                                class={ (QUIET_LINK) " pr-4 border-r border-neutral-200" }
                            { "VRE Bridge" }
                        }
                        span class="text-sm text-neutral-600" {
                            "Signed in as "
                            span class="font-bold text-neutral-900" { (viewer.name) }
                        }
                        (sign_out())
                    }
                }
            }
        }
    }
}

/// The VRE bridge's header, its banner landmark: one link home holding the logo and **DaSCH VRE
/// Bridge**, the bridge's navigation, and on the right the quiet link to the metadata editor, the
/// viewer's name and the same sign-out form as [`header`]'s.
///
/// Exactly one navigation entry is current: the one whose href is the longest match, since
/// `/vre-bridge` is a prefix of every other bridge path.
pub fn bridge_header(viewer: Option<BridgeViewer<'_>>) -> Markup {
    html! {
        header class="bg-white border-b border-neutral-200" {
            div class="flex flex-wrap items-center gap-x-8 gap-y-1 py-2 max-w-[1536px] mx-auto px-4 w-full"
            {
                a   href=(VRE_BRIDGE)
                    class="inline-flex items-center gap-3 font-display font-bold text-xl text-neutral-900"
                {
                    img src="/logo.svg" class="h-9 w-9" alt="DaSCH logo";
                    "DaSCH VRE Bridge"
                }

                @if let Some(viewer) = viewer {
                    @if !viewer.nav.is_empty() {
                        @let current = viewer
                            .nav
                            .iter()
                            .map(|(_, href)| *href)
                            .filter(|href| is_current(href, viewer.path))
                            .max_by_key(|href| href.len());
                        nav aria-label="VRE bridge" class="w-full md:w-auto" {
                            ul class="flex flex-wrap gap-1" {
                                @for (label, href) in viewer.nav {
                                    li {
                                        a   href=(href)
                                            class="inline-block px-3 py-1.5 text-sm font-bold text-neutral-700 border-b-2 border-transparent hover:bg-neutral-100 hover:text-neutral-900 aria-[current=page]:bg-primary-50 aria-[current=page]:text-primary-700 aria-[current=page]:border-primary-600"
                                            aria-current=[(current == Some(*href)).then_some("page")]
                                        { (label) }
                                    }
                                }
                            }
                        }
                    }
                    div class="flex flex-wrap items-center gap-x-4 gap-y-1 md:ml-auto" {
                        @if viewer.editor_link {
                            a href=(editor_path!("/projects")) class=(QUIET_LINK) {
                                "Metadata Editor"
                            }
                        }
                        span class="min-w-0 break-words text-sm text-neutral-700" { (viewer.name) }
                        (sign_out())
                    }
                }
            }
        }
    }
}

/// Sign-out as a `POST`, shared by both headers.
fn sign_out() -> Markup {
    html! {
        form method="post" action="/logout" {
            ({
                button("Sign out")
                    .button_type(ButtonType::Submit)
                    .variant(ButtonVariant::Outline)
                    .size(ButtonSize::Compact)
            })
        }
    }
}

/// Whether `href` is `path` or a path-segment prefix of it, so `/editor/review`
/// matches `/editor/review/0801` but not `/editor/reviewer`.
fn is_current(href: &str, path: &str) -> bool {
    path.strip_prefix(href)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Menu;

    fn viewer(menu: Menu, path: &str) -> Viewer<'_> {
        Viewer { name: "A Depositor", menu, path, bridge_link: false }
    }

    const RDU: Menu = Menu::Rdu { pending_reviews: Some(3) };

    #[test]
    fn renders_logo_and_home_link() {
        let out = header(None).into_string();
        assert!(out.contains(r#"<img src="/logo.svg""#), "{out}");
        assert!(out.contains(r#"aria-label="DaSCH Metadata Editor home""#), "{out}");
        assert!(out.contains("DaSCH Metadata Editor"), "{out}");
        assert!(out.contains(r#"href="/""#), "{out}");
    }

    #[test]
    fn signed_out_header_offers_no_sign_out_control() {
        let out = header(None).into_string();
        assert!(!out.contains("Sign out"), "{out}");
        assert!(!out.contains("/logout"), "{out}");
    }

    #[test]
    fn signed_in_header_names_the_viewer_and_posts_to_logout() {
        let out = header(Some(viewer(Menu::Depositor, "/editor/projects"))).into_string();
        assert!(out.contains("A Depositor"), "{out}");
        assert!(out.contains(r#"<form method="post" action="/logout">"#), "{out}");
    }

    #[test]
    fn sign_out_is_never_a_link() {
        let out = header(Some(viewer(Menu::Depositor, "/editor/projects"))).into_string();
        assert!(!out.contains(r#"<a href="/logout""#), "{out}");
    }

    #[test]
    fn the_viewer_name_is_escaped() {
        let out = header(Some(Viewer {
            name: "<script>alert(1)</script>",
            menu: Menu::Depositor,
            path: "/",
            bridge_link: false,
        }))
        .into_string();
        assert!(!out.contains("<script>alert(1)</script>"), "{out}");
        assert!(out.contains("&lt;script&gt;"), "{out}");
    }

    #[test]
    fn the_rdu_menu_lists_four_items_in_order_with_the_count() {
        let out = header(Some(viewer(RDU, "/editor/projects"))).into_string();
        let at = |needle: &str| out.find(needle).unwrap_or_else(|| panic!("{needle} missing: {out}"));
        let order = [
            at(r#"href="/editor/projects""#),
            at(r#"href="/editor/review""#),
            at(r#"href="/editor/approved""#),
            at(r#"href="/editor/depositors""#),
        ];
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{out}");
        assert!(out.contains("Review queue (3)"), "{out}");
        assert!(out.contains("Approved records"), "{out}");
        assert!(out.contains("Accounts"), "{out}");
    }

    #[test]
    fn an_unreadable_review_count_renders_no_parentheses() {
        let menu = Menu::Rdu { pending_reviews: None };
        let out = header(Some(viewer(menu, "/editor/projects"))).into_string();
        assert!(out.contains("Review queue<"), "{out}");
        assert!(!out.contains("Review queue ("), "{out}");

        let zero = header(Some(viewer(Menu::Rdu { pending_reviews: Some(0) }, "/"))).into_string();
        assert!(zero.contains("Review queue (0)"), "{zero}");
    }

    #[test]
    fn the_depositor_menu_offers_only_projects() {
        let out = header(Some(viewer(Menu::Depositor, "/editor/projects"))).into_string();
        assert!(out.contains(r#"href="/editor/projects""#), "{out}");
        for rdu_only in ["/editor/review", "/editor/approved", "/editor/depositors"] {
            assert!(!out.contains(rdu_only), "{rdu_only} in {out}");
        }
    }

    #[test]
    fn test_header_staff_menu_renders_no_entries_and_skips_count() {
        use std::future::Future;
        use std::task::{Context, Poll, Waker};

        use crate::view::MenuRole;

        let count = async { panic!("the review-queue count was read for Staff") };
        let mut for_role = std::pin::pin!(Menu::for_role::<std::fmt::Error>(MenuRole::Staff, count));
        let Poll::Ready(menu) = for_role.as_mut().poll(&mut Context::from_waker(Waker::noop())) else {
            panic!("the Staff menu waited on the count");
        };
        assert_eq!(menu, Menu::Staff);

        let out = header(Some(viewer(menu, "/"))).into_string();
        assert!(!out.contains("<nav"), "{out}");
        assert!(!out.contains("/projects"), "{out}");
        assert!(out.contains("A Depositor"), "{out}");
        assert!(out.contains(r#"<form method="post" action="/logout">"#), "{out}");
    }

    #[test]
    fn the_menu_precedes_the_sign_out_control_in_tab_order() {
        let out = header(Some(viewer(RDU, "/editor/projects"))).into_string();
        let sign_out = out.find(r#"action="/logout""#).expect("sign-out form renders");
        let nav = out.find(r#"<nav aria-label="Main""#).expect("menu renders");
        assert!(nav < sign_out, "{out}");
        assert!(!out.contains("md:order-"), "{out}");
    }

    #[test]
    fn no_nav_when_signed_out() {
        let out = header(None).into_string();
        assert!(!out.contains("<nav"), "{out}");
    }

    #[test]
    fn aria_current_marks_only_the_requested_item() {
        let out = header(Some(viewer(RDU, "/editor/review/0801"))).into_string();
        assert_eq!(out.matches("aria-current").count(), 1, "{out}");
        assert!(out.contains(r#"aria-current="page">Review queue (3)"#), "{out}");
    }

    #[test]
    fn current_matches_on_path_segment_boundaries() {
        assert!(is_current("/editor/review", "/editor/review"));
        assert!(is_current("/editor/review", "/editor/review/0801"));
        assert!(is_current("/editor/projects", "/editor/projects/0801/sections/overview"));
        assert!(is_current("/editor/depositors", "/editor/depositors/new"));
        assert!(!is_current("/editor/review", "/editor/reviewer"));
        assert!(!is_current("/editor/projects", "/editor/states"));
        assert!(!is_current("/editor/projects", "/"));
        assert!(!is_current("/editor/projects", ""));
        assert!(!is_current("/editor/projects", "/projects/0801"));
    }

    #[test]
    fn test_header_bridge_link_after_the_menu_and_before_the_name_exactly_when_asked() {
        for menu in [Menu::Depositor, RDU, Menu::Staff] {
            let without = header(Some(viewer(menu, "/editor/projects"))).into_string();
            assert!(!without.contains("/vre-bridge"), "{menu:?}: {without}");
            assert!(!without.contains("VRE Bridge"), "{menu:?}: {without}");

            let with = header(Some(Viewer { bridge_link: true, ..viewer(menu, "/editor/projects") })).into_string();
            let link = with
                .find(r#"<a href="/vre-bridge""#)
                .unwrap_or_else(|| panic!("{menu:?}: {with}"));
            assert!(with[link..].contains(">VRE Bridge</a>"), "{menu:?}: {with}");
            assert!(link < with.find("Signed in as").expect("the name renders"), "{menu:?}: {with}");
            if let Some(nav_end) = with.find("</nav>") {
                assert!(nav_end < link, "{menu:?}: {with}");
            }
            assert_eq!(
                with.matches("aria-current").count(),
                menu.items().len().min(1),
                "{menu:?}: {with}"
            );
        }
    }

    const NAV: &[(&str, &str)] = &[
        ("Status", "/vre-bridge"),
        ("History", "/vre-bridge/history"),
        ("Overrides", "/vre-bridge/overrides"),
    ];

    fn member(path: &str) -> BridgeViewer<'_> {
        BridgeViewer { name: "A Member", path, nav: NAV, editor_link: false }
    }

    #[test]
    fn test_bridge_header_marks_the_longest_matching_entry_current() {
        for (path, current) in [
            ("/vre-bridge", "Status"),
            ("/vre-bridge/history", "History"),
            ("/vre-bridge/overrides/confirm", "Overrides"),
        ] {
            let out = bridge_header(Some(member(path))).into_string();
            assert_eq!(out.matches("aria-current").count(), 1, "{path}: {out}");
            assert!(out.contains(&format!(r#"aria-current="page">{current}</a>"#)), "{path}: {out}");
        }
    }

    #[test]
    fn test_bridge_header_brand_nav_name_and_sign_out() {
        let out = bridge_header(Some(member("/vre-bridge"))).into_string();
        assert!(out.contains(r#"<nav aria-label="VRE bridge""#), "{out}");
        let brand = out.find(r#"<a href="/vre-bridge""#).expect("the brand link renders");
        let brand_end = brand + out[brand..].find("</a>").expect("the brand link closes");
        assert!(out[brand..brand_end].contains(r#"alt="DaSCH logo""#), "{out}");
        assert!(out[brand..brand_end].contains("DaSCH VRE Bridge"), "{out}");
        assert!(out.contains("A Member"), "{out}");
        assert!(!out.contains("Signed in as"), "{out}");
        assert!(out.contains(r#"<form method="post" action="/logout">"#), "{out}");
        assert!(!out.contains("DaSCH Metadata Editor"), "{out}");
    }

    #[test]
    fn test_bridge_header_editor_link_only_when_asked() {
        let out = bridge_header(Some(member("/vre-bridge"))).into_string();
        assert!(!out.contains("/projects"), "{out}");
        assert!(!out.contains("Metadata Editor"), "{out}");
        let with = bridge_header(Some(BridgeViewer { editor_link: true, ..member("/vre-bridge") })).into_string();
        let link = with.find(r#"<a href="/editor/projects""#).expect("the editor link renders");
        assert!(
            with[link..].starts_with(r#"<a href="/editor/projects" class="text-sm text-neutral-600"#),
            "{with}"
        );
        assert!(with[link..].contains(">Metadata Editor</a>"), "{with}");
        assert!(link < with.find("A Member").expect("the name renders"), "{with}");
    }

    #[test]
    fn test_bridge_header_no_nav_for_an_empty_list() {
        let out =
            bridge_header(Some(BridgeViewer { nav: &[], editor_link: true, ..member("/vre-bridge") })).into_string();
        assert!(!out.contains("<nav"), "{out}");
        assert!(out.contains("Metadata Editor"), "{out}");
        let signed_out = bridge_header(None).into_string();
        assert!(!signed_out.contains("<nav"), "{signed_out}");
        assert!(!signed_out.contains("/logout"), "{signed_out}");
    }
}
