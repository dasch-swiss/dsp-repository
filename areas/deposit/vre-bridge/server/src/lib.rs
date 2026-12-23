//! The VRE bridge's entry crate (`areas/deposit/ADR-0005`, role `server`): [`VreBridge`], which
//! `deposit-server` builds from its configuration and starts; the recovery and the
//! refresh at start, the nightly run and its schedule, and the operator's refresh; and one refresh
//! of an allowlisted project, from the change check to both subtrees' Ready tokens; and the
//! bridge's pages ([`VreBridge::router`]), over `vre-bridge-web`'s views and `vre-bridge-ports`.
//!
//! Every `vre-bridge-store` call, the unpacking, the lift, the shipped-input digest and the
//! removal of the private work directory block, so they run in `spawn_blocking` with owned
//! arguments; a `GenerationWriter` never lives across an `.await`. The network goes through
//! [`Vre`], the outcome through [`Report`], the time through [`Clock`], so tests replace each.
//! A panic raised by that work may quote the data it handles; [`panic_payload_withheld`] tells a
//! panic hook so.

#![cfg_attr(
    not(test),
    deny(
        clippy::expect_used,
        clippy::unwrap_used,
        clippy::panic,
        clippy::unreachable,
        clippy::disallowed_methods,
        clippy::disallowed_types
    )
)]

mod activity;
mod bridge;
mod clock;
mod empty;
mod expiry;
mod history;
mod ledger;
mod nightly;
mod page_refresh;
mod refresh;
mod report;
mod schedule;
mod shown_history;
mod space;
mod start_refresh;
mod vre;
mod web;
mod withhold;

pub use bridge::{Inactive, VreBridge, EXIT_LOCKED, EXIT_UNUSABLE};
pub use clock::{Clock, SystemClock};
pub use refresh::{sweep_dump_dirs, Busy, Refresher};
pub use report::{LeftOutCount, LeftOutOf, LogReport, RefreshReport, RefreshSizes, Report, METER_SCOPE};
pub use vre::Vre;
/// The settings as `deposit-server`'s loader reads them; `vre-bridge-core` is visible to this
/// crate alone.
pub use vre_bridge_core::{RawSettings, SigningKeyFiles};
/// What started a refresh, and the key of the history row it opened, as a [`RefreshReport`]
/// carries them.
pub use vre_bridge_store::history::{EventKey, Trigger, HISTORY_FILE};
/// What a project has online, as [`Report::online`] is told.
pub use vre_bridge_store::{Online, OnlineSizes};
pub use web::BridgeWeb;
pub use withhold::panic_payload_withheld;

#[cfg(test)]
mod bridge_tests;
#[cfg(test)]
mod empty_tests;
#[cfg(test)]
mod expiry_tests;
#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod left_out_tests;
#[cfg(test)]
mod nightly_tests;
#[cfg(test)]
mod overrides_tests;
#[cfg(test)]
mod page_refresh_tests;
#[cfg(test)]
mod refresh_tests;
#[cfg(test)]
mod report_tests;
#[cfg(test)]
mod schedule_tests;
#[cfg(test)]
mod start_refresh_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod web_tests;
