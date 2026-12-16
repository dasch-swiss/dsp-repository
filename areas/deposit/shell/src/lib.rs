//! `deposit-shell`: the Deposit Area's document shell (`areas/deposit/ADR-0004`). It depends on
//! no capability crate (ADR-0003), so it returns `Markup` and each caller
//! turns it into a response.
//!
//! Each app's base is declared once, in [`apps`]. The routes it links are otherwise string
//! literals, a coupling to the capabilities' route tables that no compiler checks: the status pages
//! link `/projects`, the area's home route, `/vre-bridge` for Staff, or `/` with no viewer
//! ([`view::Home`]); the editor's header links `/`, posts to `/logout`, its menu links `/projects`,
//! `/review`, `/approved` and `/depositors`, and its quiet link `/vre-bridge`; the bridge's header
//! links `/vre-bridge` and `/projects` and takes the rest of its navigation from the bridge;
//! [`sign_in::login_url`] builds `/login`, and [`sign_in::safe_next`] refuses `/login` and
//! `/login/…` as destinations. The document loads `/logo.svg`, `/vendor/datastar.js` and
//! `/telemetry.js`, which the server serves. Only the menu hrefs and the two cross-links are
//! checked, by `cross_capability::header_menu` in `deposit-server`; no compiler or test checks the
//! rest.

pub mod apps;
mod components;
pub mod pages;
pub mod sign_in;
pub mod view;

pub use components::{form_card, impact_card};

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
