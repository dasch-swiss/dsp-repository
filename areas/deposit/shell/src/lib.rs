//! `deposit-shell`: the Deposit Area's document shell (`areas/deposit/ADR-0004`). It depends on
//! no capability crate (ADR-0003), so it returns `Markup` and each caller
//! turns it into a response.
//!
//! Each app's base is declared once, in [`apps`]: the editor's pages are under `/editor`, the VRE
//! bridge's under `/vre-bridge`, and every app path this crate links is built from them. The status
//! pages link `/editor/projects` for RDU and depositors, `/vre-bridge` for Staff, or `/` with no
//! viewer ([`view::Home`]); the editor's header links `/`, posts to `/logout`, its menu links
//! `/editor/projects`, `/editor/review`, `/editor/approved` and `/editor/depositors`, and its quiet
//! link `/vre-bridge`; the bridge's header links `/vre-bridge` and `/editor/projects` and takes the
//! rest of its navigation from the bridge. Each path below an app's base is a literal, a
//! coupling to the capabilities' route tables that no compiler checks; only the menu hrefs and the
//! two cross-links are checked, by `cross_capability::header_menu` in `deposit-server`. The sign-in
//! and infrastructure routes stay at the root: [`sign_in::login_url`] builds `/login`,
//! [`sign_in::safe_next`] refuses `/login` and `/login/…` as destinations, and the document loads
//! `/logo.svg`, `/vendor/datastar.js` and `/telemetry.js`, which the server serves.

pub mod apps;
mod components;
pub mod pages;
pub mod sign_in;
pub mod view;

pub use components::{form_card, impact_card};

pub const VERSION: &str = match option_env!("DEPOSIT_VERSION") {
    Some(version) => version,
    None => "dev",
};

/// What a depositor is told if they find their way to an RDU-only page.
///
/// Deliberately says nothing about what the page holds. Unlike the project 403,
/// where the reader supplied the shortcode themselves, there is nothing here the
/// reader already knows.
pub const RDU_ONLY: &str = "This page is available to RDU members only.";

/// What a DaSCH member account is told on an editor or identity page, whose home is the VRE
/// bridge.
pub const NOT_FOR_STAFF: &str = "This page is not available to a DaSCH member account.";

/// What an account outside `staff` is told on a VRE bridge page.
pub const STAFF_ONLY: &str = "This page is available to DaSCH members only.";
