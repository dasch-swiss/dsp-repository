//! `vre-bridge-web`: the VRE bridge's pages (`areas/deposit/ADR-0005`, role `web`), plain
//! `fn(...) -> Markup` over `deposit-shell`'s bridge document. It holds no handler and no axum:
//! `vre-bridge-server` decides what a request gets and calls these.

use deposit_shell::view::{bridge_page, BridgeViewer, Home};
use maud::Markup;

pub mod history;
pub mod status;

/// Secondary text: times, "Never", the line standing for a missing history.
const MUTED: &str = "text-neutral-600";

/// The bridge's navigation, `(label, href)` in display order. Every href is a route of
/// `vre-bridge-server`, which its route test checks.
pub const NAV: &[(&str, &str)] = &[("Status", "/vre-bridge")];

/// The History page, linked from the status page and the inactive page.
const HISTORY_HREF: &str = "/vre-bridge/history";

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

#[cfg(test)]
pub(crate) const FRAME: Frame<'static> = Frame {
    traceparent: None,
    css_href: "/assets/app.css",
    name: "Pat Keller",
    path: "/vre-bridge",
    editor_link: true,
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
        assert!(out.contains(r#"<a href="/projects" class="text-primary-600"#), "{out}");
        assert!(out.contains("Metadata Editor"), "{out}");
        assert!(out.contains("Pat Keller"), "{out}");
    }
}
