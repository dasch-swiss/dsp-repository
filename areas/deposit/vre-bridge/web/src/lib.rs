//! `vre-bridge-web`: the VRE bridge's pages (`areas/deposit/ADR-0005`, role `web`), plain
//! `fn(...) -> Markup` over `deposit-shell`'s bridge document. It holds no handler and no axum:
//! `vre-bridge-server` decides what a request gets and calls these.

use deposit_shell::apps::{bridge_path, VRE_BRIDGE};
use deposit_shell::view::{bridge_page, BridgeViewer, Home};
use maud::Markup;

pub mod history;
pub mod overrides;
pub mod status;

/// Secondary text: times, "Never", the line standing for a missing history.
const MUTED: &str = "text-neutral-600";

/// The bridge's navigation, `(label, href)` in display order. Every href is a route of
/// `vre-bridge-server`, which its route test checks.
pub const NAV: &[(&str, &str)] = &[("Status", VRE_BRIDGE), ("History", HISTORY_HREF)];

/// [`NAV`] with the Overrides page, for an active bridge whose overrides are on.
pub const NAV_WITH_OVERRIDES: &[(&str, &str)] = &[
    ("Status", VRE_BRIDGE),
    ("History", HISTORY_HREF),
    ("Overrides", overrides::OVERRIDES_HREF),
];

/// The History page.
pub const HISTORY_HREF: &str = bridge_path!("/history");

/// Where a project's Refresh button posts; `shortcode` has passed `is_shortcode`.
#[must_use]
pub fn refresh_href(shortcode: &str) -> String {
    format!("{VRE_BRIDGE}/projects/{shortcode}/refresh")
}

const H1: &str = "font-display font-semibold text-2xl text-neutral-900";
const H2: &str = "font-display font-semibold text-lg text-neutral-900";

/// What every bridge page needs besides its content: the document's parts and who is signed in.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    pub traceparent: Option<&'a str>,
    pub css_href: &'a str,
    /// The signed-in account's display name, never the address.
    pub name: &'a str,
    /// The request path, without the query.
    pub path: &'a str,
    /// Whether the header links to the metadata editor.
    pub editor_link: bool,
    /// Whether the header lists the Overrides page: the bridge is active and its overrides on.
    pub overrides: bool,
}

impl Frame<'_> {
    /// The header's navigation.
    #[must_use]
    pub fn nav(&self) -> &'static [(&'static str, &'static str)] {
        if self.overrides {
            NAV_WITH_OVERRIDES
        } else {
            NAV
        }
    }
}

/// A page in the bridge's document; `title` gains " — DaSCH VRE Bridge".
fn render(frame: &Frame<'_>, title: &str, nav: &[(&str, &str)], content: Markup) -> Markup {
    let viewer = BridgeViewer {
        name: frame.name,
        path: frame.path,
        nav,
        editor_link: frame.editor_link,
    };
    bridge_page(
        &format!("{title} — DaSCH VRE Bridge"),
        frame.traceparent,
        frame.css_href,
        Some(viewer),
        content,
    )
}

/// The 403 for an account outside `staff`: the shell's body with [`deposit_shell::STAFF_ONLY`]
/// and a link to `home`, and no navigation, since none of it is the account's.
#[must_use]
pub fn forbidden(frame: &Frame<'_>, home: Home) -> Markup {
    render(
        frame,
        "No access",
        &[],
        deposit_shell::pages::forbidden::forbidden(deposit_shell::STAFF_ONLY, home),
    )
}

/// The bridge's 404, for a malformed shortcode or project: the shell's body with a link to
/// `home`.
#[must_use]
pub fn not_found(frame: &Frame<'_>, home: Home) -> Markup {
    render(
        frame,
        "Not found",
        frame.nav(),
        deposit_shell::pages::not_found::not_found(home),
    )
}

#[cfg(test)]
pub(crate) const FRAME: Frame<'static> = Frame {
    traceparent: None,
    css_href: "/assets/app.css",
    name: "Pat Keller",
    path: "/vre-bridge",
    editor_link: true,
    overrides: false,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_forbidden_has_no_nav_the_staff_only_text_and_the_given_home() {
        let out = forbidden(&FRAME, Home::PROJECTS).into_string();
        assert!(out.contains("<title>No access — DaSCH VRE Bridge</title>"), "{out}");
        assert!(out.contains(deposit_shell::STAFF_ONLY), "{out}");
        assert!(!out.contains("<nav"), "{out}");
        assert!(out.contains(r#"<a href="/editor/projects" class="text-primary-600"#), "{out}");
        assert!(out.contains("Metadata Editor"), "{out}");
        assert!(out.contains("Pat Keller"), "{out}");
    }

    #[test]
    fn test_not_found_is_the_shells_body_titled_in_the_bridge_with_the_given_home() {
        let out = not_found(&FRAME, Home::BRIDGE).into_string();
        assert!(out.contains("<title>Not found — DaSCH VRE Bridge</title>"), "{out}");
        assert!(out.contains(r#"<a href="/vre-bridge" class="text-primary-600"#), "{out}");
        assert!(out.contains("Go to the VRE Bridge"), "{out}");
    }
}
