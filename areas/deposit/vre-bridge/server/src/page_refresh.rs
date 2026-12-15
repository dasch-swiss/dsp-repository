//! A member's refresh of one project from the page: one forced refresh through
//! [`Active::refresh_guarded`], in a background task, while the request answers at once.

use std::sync::Arc;

use tokio::time::Instant;
use tracing::{error, warn};
use vre_bridge_core::{AllowlistEntry, FailureReason, Outcome};
use vre_bridge_ports::Principal;
use vre_bridge_store::history::Trigger;
use vre_bridge_store::{Lock, OnlineSizes, Space};

use crate::bridge::Active;
use crate::ledger::Status;
use crate::refresh::spawn_blocking;
use crate::space::Location;
use crate::withhold::withhold;
use crate::Busy;

/// What a page refresh request did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageRefresh {
    /// The refresh runs in the background.
    Started,
    /// The lock is held by a nightly run or another refresh; nothing started.
    LockHeld,
    /// The project is not on the allowlist; nothing started.
    NotAllowlisted,
    /// The free space of `sync` or `media` is below what the project's last write took there;
    /// nothing started.
    NoSpace,
    /// The lock could not be taken for another reason than a holder; reported as a failure.
    Failed,
    /// The bridge is inactive; nothing started.
    Inactive,
}

impl PageRefresh {
    /// The request log's `vre_bridge.result`, and the status page's `notice` for a refusal or a
    /// failure.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::LockHeld => "lock_held",
            Self::NotAllowlisted => "not_allowlisted",
            Self::NoSpace => "no_space",
            Self::Failed => "failed",
            Self::Inactive => "inactive",
        }
    }
}

impl Active {
    /// Starts `member`'s forced refresh of `shortcode` without waiting for the lock. The history
    /// gets one row: a `refresh` row with the member's account id, opened here and closed by the
    /// refresh's report, or a `refresh_refused` row when nothing starts. The task holds the lock
    /// and the [`Activity`](crate::activity::Activity) to its end, and is never aborted.
    ///
    /// The refresh is forced and so writes a whole generation: it is refused when the free space
    /// of `sync` or `media`, sampled now, is below what the project's last write took there (see
    /// [`lacks_space`]).
    pub(crate) async fn page_refresh(self: &Arc<Self>, shortcode: &str, member: &Principal) -> PageRefresh {
        let Some(entry) = self.entry(shortcode) else {
            self.refused_row(shortcode, None, PageRefresh::NotAllowlisted.as_str(), member);
            return PageRefresh::NotAllowlisted;
        };
        if self.lacks_space_for(shortcode).await {
            self.refused_row(shortcode, Some(&entry), PageRefresh::NoSpace.as_str(), member);
            return PageRefresh::NoSpace;
        }
        let path = self.settings.lock_file.clone();
        let taken = spawn_blocking(move || Lock::try_acquire(&path)).await;
        let started = Instant::now();
        let lock = match taken {
            Ok(Ok(Some(lock))) => lock,
            Ok(Ok(None)) => {
                self.refused_row(shortcode, Some(&entry), PageRefresh::LockHeld.as_str(), member);
                return PageRefresh::LockHeld;
            }
            Ok(Err(e)) => {
                error!(
                    project = %shortcode,
                    vre_bridge.trigger = "page",
                    auth.subject = %member.account_id,
                    error = %e,
                    "the lock cannot be taken; nothing is refreshed"
                );
                return self.page_failed(&entry, member, FailureReason::Store, started);
            }
            Err(_) => {
                error!(
                    project = %shortcode,
                    vre_bridge.trigger = "page",
                    auth.subject = %member.account_id,
                    "taking the lock panicked; nothing is refreshed"
                );
                return self.page_failed(&entry, member, FailureReason::Internal, started);
            }
        };
        let key = self.page_row(&entry, member);
        let held = self.page_running(Arc::new(lock), shortcode, &member.display_name);
        let active = Arc::clone(self);
        tokio::spawn(withhold(async move {
            let key = key.as_ref();
            let refreshed = active
                .refresh_guarded(&held.lock, &entry, true, Trigger::Page, key, started)
                .await;
            if let Err(Busy) = refreshed {
                active.give_up(&entry, Trigger::Page, key, started);
            }
            drop(held);
        }));
        PageRefresh::Started
    }

    /// Whether a new generation of `shortcode` would not fit, by [`lacks_space`] over a fresh
    /// sample and the ledger's sizes of its last write. Without a known size it fits; a location
    /// whose sample cannot be read is not checked, and logged, so a broken sample does not stop
    /// every page refresh.
    async fn lacks_space_for(&self, shortcode: &str) -> bool {
        let Some(Status::Online { sizes: Some(sizes), .. }) = self.ledger.get(shortcode).map(|state| state.status)
        else {
            return false;
        };
        self.sample_spaces(&[Location::Sync, Location::Media]).await;
        let sync = self.spaces.get(Location::Sync).flatten();
        let media = self.spaces.get(Location::Media).flatten();
        if sync.is_none() || media.is_none() {
            warn!(
                project = %shortcode,
                "the free space cannot be read; the page refresh is not checked against it"
            );
        }
        lacks_space(sync, media, sizes)
    }

    /// A page refresh that could not take the lock, reported as failed through its own row.
    fn page_failed(
        &self,
        entry: &AllowlistEntry,
        member: &Principal,
        why: FailureReason,
        started: Instant,
    ) -> PageRefresh {
        let key = self.page_row(entry, member);
        self.report_unrefreshed(entry, Outcome::Failed(why), Trigger::Page, key.as_ref(), started);
        PageRefresh::Failed
    }
}

/// Whether a generation the size of `last` would not fit: the free space of `sync` or `media`
/// below `last`'s size there, or, when the two are one file system, below both sizes together.
/// A location that could not be read (`None`) is not checked.
pub(crate) fn lacks_space(sync: Option<Space>, media: Option<Space>, last: OnlineSizes) -> bool {
    match (sync, media) {
        (Some(sync), Some(media)) if sync.device == media.device && sync.total == media.total => {
            sync.free.min(media.free) < last.sync.saturating_add(last.media)
        }
        (sync, media) => sync.is_some_and(|s| s.free < last.sync) || media.is_some_and(|m| m.free < last.media),
    }
}
