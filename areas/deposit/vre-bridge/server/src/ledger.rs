//! [`ProjectLedger`]: what the bridge knows of each project in memory, since its start. The
//! project gauges and the status page read it; [`Ledgered`] writes it from every report, so no
//! reader touches the file system for it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use vre_bridge_core::Outcome;
use vre_bridge_store::{Online, OnlineSizes};

use crate::{RefreshReport, Report};

/// What each project has online and how its last refresh ended, by shortcode. Cloning shares it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProjectLedger(Arc<Mutex<BTreeMap<String, ProjectState>>>);

/// One project's entry; times are seconds since the epoch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ProjectState {
    pub(crate) status: Status,
    /// The last refresh that ended `unchanged` or `refreshed`, or the token's write time.
    pub(crate) last_check: Option<u64>,
    /// How the last refresh ended, since the start or, with a history, before it; never
    /// [`Outcome::Removed`].
    pub(crate) last_outcome: Option<Outcome>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Status {
    /// Not reported yet: the gauges emit no point for it.
    #[default]
    Unknown,
    /// Reported without a valid pair of tokens.
    Offline,
    /// Online; `sizes` is `None` when the generation could not be measured.
    Online { last_write: u64, sizes: Option<OnlineSizes> },
}

fn epoch_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn epoch_secs_utc(time: DateTime<Utc>) -> u64 {
    u64::try_from(time.timestamp()).unwrap_or(0)
}

impl ProjectLedger {
    /// The map; a poisoned lock is taken as is, since no update can panic partway.
    fn entries(&self) -> MutexGuard<'_, BTreeMap<String, ProjectState>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn get(&self, project: &str) -> Option<ProjectState> {
        self.entries().get(project).copied()
    }

    /// Calls `f` for each known project, in shortcode order, under the map's lock.
    pub(crate) fn each(&self, mut f: impl FnMut(&str, &ProjectState)) {
        for (project, state) in self.entries().iter() {
            f(project, state);
        }
    }

    /// Drops every project but `listed`.
    pub(crate) fn keep_only(&self, listed: &BTreeSet<&str>) {
        self.entries().retain(|project, _| listed.contains(project.as_str()));
    }

    /// What an allowlisted project has online, as read after recovery.
    pub(crate) fn online(&self, project: &str, online: Option<Online>) {
        let mut entries = self.entries();
        let state = entries.entry(project.to_owned()).or_default();
        match online {
            None => state.status = Status::Offline,
            Some(online) => {
                let written = epoch_secs(online.written_at);
                state.status = Status::Online { last_write: written, sizes: online.sizes };
                state.last_check = Some(state.last_check.map_or(written, |at| at.max(written)));
            }
        }
    }

    /// A last check the history holds from before this process, kept when later than the one
    /// known.
    pub(crate) fn seed_last_check(&self, project: &str, at: DateTime<Utc>) {
        let at = epoch_secs_utc(at);
        let mut entries = self.entries();
        let state = entries.entry(project.to_owned()).or_default();
        state.last_check = Some(state.last_check.map_or(at, |known| known.max(at)));
    }

    /// The last outcome the history holds from before this process, kept unless a refresh since
    /// has set one.
    pub(crate) fn seed_last_outcome(&self, project: &str, outcome: Outcome) {
        let mut entries = self.entries();
        let state = entries.entry(project.to_owned()).or_default();
        state.last_outcome.get_or_insert(outcome);
    }

    /// Moves the project's entry on with a refresh report; a removal drops it.
    pub(crate) fn refresh(&self, r: &RefreshReport) {
        let mut entries = self.entries();
        if r.outcome == Outcome::Removed {
            entries.remove(&r.project);
            return;
        }
        // A removal that failed names no server: it is no refresh of an allowlisted project.
        if r.server.is_none() {
            return;
        }
        let ended = epoch_secs_utc(r.ended_at);
        let state = entries.entry(r.project.clone()).or_default();
        state.last_outcome = Some(r.outcome);
        match (r.outcome, r.sizes) {
            (Outcome::Refreshed, Some(sizes)) => {
                state.status = Status::Online {
                    last_write: ended,
                    sizes: Some(OnlineSizes { sync: sizes.snapshot, media: sizes.media }),
                };
                state.last_check = Some(ended);
            }
            (Outcome::Empty, _) => state.status = Status::Offline,
            (Outcome::Unchanged, _) if !matches!(state.status, Status::Offline) => state.last_check = Some(ended),
            _ => {}
        }
    }
}

/// A [`Report`] that writes the ledger, then hands the report on.
pub(crate) struct Ledgered {
    pub(crate) ledger: ProjectLedger,
    pub(crate) inner: Arc<dyn Report>,
}

impl Report for Ledgered {
    fn refresh(&self, report: &RefreshReport) {
        self.ledger.refresh(report);
        self.inner.refresh(report);
    }

    fn online(&self, project: &str, online: Option<Online>) {
        self.ledger.online(project, online);
        self.inner.online(project, online);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use vre_bridge_core::{FailureReason, ServerId};

    use super::*;

    fn report(project: &str, server: Option<&str>, outcome: Outcome) -> RefreshReport {
        RefreshReport {
            project: project.to_owned(),
            server: server.map(|id| ServerId::parse(id).unwrap()),
            outcome,
            duration: Duration::ZERO,
            ended_at: "2026-11-20T02:10:00Z".parse().unwrap(),
            sizes: None,
            left_out: None,
            trigger: crate::Trigger::Nightly,
            event_key: None,
        }
    }

    #[test]
    fn test_refresh_keeps_the_last_outcome_and_a_removal_drops_the_project() {
        let ledger = ProjectLedger::default();
        let failed = Outcome::Failed(FailureReason::Unreachable);
        ledger.refresh(&report("0803", Some("prod"), failed));
        assert_eq!(ledger.get("0803").unwrap().last_outcome, Some(failed));

        ledger.refresh(&report("0803", Some("prod"), Outcome::Unchanged));
        assert_eq!(ledger.get("0803").unwrap().last_outcome, Some(Outcome::Unchanged));

        ledger.refresh(&report("0803", None, Outcome::Removed));
        assert_eq!(ledger.get("0803"), None);
    }

    #[test]
    fn test_an_empty_project_is_offline_until_it_is_refreshed_again() {
        let ledger = ProjectLedger::default();
        let sizes = Some(crate::RefreshSizes { dump: 1, unpacked: 1, snapshot: 1, media: 1 });
        let refreshed = RefreshReport { sizes, ..report("0803", Some("prod"), Outcome::Refreshed) };
        for outcome in [Outcome::Empty, Outcome::Unchanged] {
            ledger.refresh(&refreshed);
            assert!(matches!(ledger.get("0803").unwrap().status, Status::Online { .. }));
            ledger.refresh(&report("0803", Some("prod"), Outcome::Empty));
            ledger.refresh(&report("0803", Some("prod"), outcome));
            assert_eq!(ledger.get("0803").unwrap().status, Status::Offline, "{outcome:?}");
        }
    }

    #[test]
    fn test_a_seeded_last_outcome_never_replaces_one_a_refresh_set() {
        let ledger = ProjectLedger::default();
        let failed = Outcome::Failed(FailureReason::Unreachable);
        ledger.seed_last_outcome("0803", failed);
        assert_eq!(ledger.get("0803").unwrap().last_outcome, Some(failed));

        ledger.refresh(&report("0854", Some("prod"), Outcome::Unchanged));
        ledger.seed_last_outcome("0854", failed);
        assert_eq!(ledger.get("0854").unwrap().last_outcome, Some(Outcome::Unchanged));
    }

    #[test]
    fn test_a_failed_removal_names_no_server_and_is_not_kept() {
        let ledger = ProjectLedger::default();
        ledger.refresh(&report("0854", None, Outcome::Failed(FailureReason::Store)));
        assert_eq!(ledger.get("0854"), None);
    }
}
