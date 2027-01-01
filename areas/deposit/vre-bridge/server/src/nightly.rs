//! The nightly run: under the lock, once per local date, the sweep of leftover dump directories,
//! recovery, the removal of projects no longer allowlisted, then a refresh of each allowlisted
//! project, a busy one retried later in the same run.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Datelike as _, NaiveDate, Utc, Weekday};
use tokio::time::Instant;
use tracing::{error, info, warn, Instrument as _};
use vre_bridge_core::{Allowlist, AllowlistEntry, Demand, FailureReason, Outcome};
use vre_bridge_store::history::Trigger;
use vre_bridge_store::{EmptyRecords, Lock, Online, RecoveryReport, RemovalReport, StoreError};

use crate::bridge::{log_recovery, online_of, sweep_and_log, Active};
use crate::withhold::spawn_blocking;
use crate::RefreshReport;

/// How often a run tries the lock again while someone else holds it.
const LOCK_RETRY: Duration = Duration::from_secs(1);

/// How often a run still waiting for the lock says so again.
const LOCK_WAIT_LOGGED: Duration = Duration::from_secs(600);

/// The `project` of a failed removal's report when the locations could not be listed: not a
/// shortcode, so it names no project.
pub(crate) const NO_PROJECT: &str = "(none)";

/// A project whose dump slot was busy, waiting for its next try.
struct Waiting<'a> {
    entry: &'a AllowlistEntry,
    not_before: DateTime<Utc>,
    /// Retries made so far.
    retries: u64,
    started: Instant,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Run {
    pub(crate) demand: Demand,
    pub(crate) trigger: Trigger,
}

fn nightly_demand(date: NaiveDate) -> Demand {
    match date.weekday() {
        Weekday::Sun => Demand::IfOutputDiffers,
        _ => Demand::IfChanged,
    }
}

/// What the run did before the projects.
struct Prepared {
    recovered: RecoveryReport,
    removed: Result<RemovalReport, StoreError>,
    /// What each allowlisted project has online after recovery and removal, in allowlist order.
    online: Vec<(String, Option<Online>)>,
}

impl Active {
    /// One nightly run of local date `today`, the date it was scheduled for. It waits for the
    /// lock, then does nothing if the nightly-run record holds that date; otherwise it records the
    /// date before anything else, so a run cut short is not run again that night. The lock is
    /// held to the run's end, retries included, and the page shows the run from when it holds the
    /// lock to when it releases it. The run reads the effective allowlist once, when it holds the
    /// lock: an override applied meanwhile acts at the next run.
    pub(crate) async fn nightly_run(self: &Arc<Self>, today: NaiveDate) {
        let span = tracing::info_span!("nightly_run", date = %today);
        async {
            let Some(lock) = self.lock_waiting("the nightly run").await else {
                return;
            };
            let held = self.nightly_running(lock);
            let lock = &held.lock;
            let allowlist = self.allowlist();
            let Some(prepared) = self.prepare(lock, today, &allowlist).await else {
                return;
            };
            let row = self.nightly_row();
            info!("the nightly run started");
            log_recovery(&prepared.recovered);
            self.report_removal(prepared.removed);
            self.report_online(prepared.online);
            let run = Run { demand: nightly_demand(today), trigger: Trigger::Nightly };
            self.refresh_all(lock, allowlist.entries(), run).await;
            row.finish();
            info!("the nightly run ended");
        }
        .instrument(span)
        .await;
    }

    /// Takes the lock for `who`, trying again every [`LOCK_RETRY`] with an async sleep in real
    /// time; `None` when it cannot be taken for another reason than a holder. The first wait is
    /// logged at info level, a long one at warning level every [`LOCK_WAIT_LOGGED`].
    pub(crate) async fn lock_waiting(&self, who: &str) -> Option<Arc<Lock>> {
        let started = Instant::now();
        let mut next_log = started + LOCK_WAIT_LOGGED;
        let mut told = false;
        loop {
            let path = self.settings.lock_file.clone();
            match spawn_blocking(move || Lock::try_acquire(&path)).await {
                Ok(Ok(Some(lock))) => return Some(Arc::new(lock)),
                Ok(Ok(None)) => {
                    if !told {
                        info!("the lock is held; {who} waits for it");
                        told = true;
                    }
                    if Instant::now() >= next_log {
                        warn!(waited_secs = started.elapsed().as_secs(), "{who} still waits for the lock");
                        next_log += LOCK_WAIT_LOGGED;
                    }
                    tokio::time::sleep(LOCK_RETRY).await;
                }
                Ok(Err(e)) => {
                    error!(error = %e, "the lock cannot be taken; {who} is skipped");
                    return None;
                }
                Err(join) => {
                    error!(panicked = join.is_panic(), "taking the lock did not finish; {who} is skipped");
                    return None;
                }
            }
        }
    }

    /// The record, the sweep, recovery and removal, in that order; `None` when the run is not
    /// to go on. The projects without a token are taken first, so removal deletes only a
    /// directory that had no token when the run began.
    async fn prepare(&self, lock: &Arc<Lock>, today: NaiveDate, allowlist: &Allowlist) -> Option<Prepared> {
        let lock = Arc::clone(lock);
        let work_dir = self.settings.work_dir.clone();
        let subtrees = self.subtrees.clone();
        let records = EmptyRecords::beside(&self.settings.lock_file);
        let shortcodes = allowlist.shortcodes();
        let clock = Arc::clone(&self.clock);
        let prepared = spawn_blocking(move || {
            if lock.nightly_done_on(today) {
                return Ok(None);
            }
            lock.record_nightly(today)?;
            let tokenless = subtrees.tokenless_projects();
            sweep_and_log(&work_dir);
            let recovered = subtrees.recover(&shortcodes, clock.now());
            let removed = subtrees.remove_unlisted(&shortcodes, &tokenless);
            if let Err(e) = records.delete_unlisted(&shortcodes) {
                warn!(error = %e, "the empty record of a project no longer allowlisted cannot be deleted");
            }
            let online = online_of(&subtrees, shortcodes);
            Ok::<_, StoreError>(Some(Prepared { recovered, removed, online }))
        })
        .await;
        match prepared {
            Ok(Ok(Some(prepared))) => Some(prepared),
            Ok(Ok(None)) => {
                info!("this date's nightly run has started already; nothing to do");
                None
            }
            Ok(Err(e)) => {
                error!(error = %e, "the nightly-run record cannot be written; the nightly run is skipped");
                None
            }
            Err(join) => {
                error!(panicked = join.is_panic(), "the nightly run's preparation did not finish");
                None
            }
        }
    }

    /// Each withdrawn project is reported as outcome `removed`, which logs it at warning level. A
    /// removal that failed is reported as failed with reason `store`, one per project, or once for
    /// [`NO_PROJECT`] when the locations could not be listed, so the outcome metric sees it.
    fn report_removal(&self, removed: Result<RemovalReport, StoreError>) {
        let removed = match removed {
            Ok(removed) => removed,
            Err(e) => {
                error!(error = %e, "removing projects no longer allowlisted failed");
                self.report_removed(NO_PROJECT.to_owned(), Outcome::Failed(FailureReason::Store));
                return;
            }
        };
        for project in removed.withdrawn {
            self.report_removed(project, Outcome::Removed);
        }
        for project in &removed.deleted {
            info!(project = %project, "the data of a project no longer allowlisted is deleted");
        }
        for (project, e) in removed.failed {
            error!(project = %project, error = %e, "removing a project no longer allowlisted failed");
            self.report_removed(project, Outcome::Failed(FailureReason::Store));
        }
    }

    /// A removal's report: no server, since the project's allowlist entry is gone.
    fn report_removed(&self, project: String, outcome: Outcome) {
        self.report.refresh(&RefreshReport {
            project,
            server: None,
            outcome,
            duration: Duration::ZERO,
            ended_at: self.clock.now(),
            sizes: None,
            left_out: None,
            trigger: Trigger::Nightly,
            event_key: None,
        });
    }

    /// Refreshes each of `entries` once, as `run` says; a busy one is queued and retried after
    /// `EDITOR_VRE_BRIDGE_DUMP_RETRY_SECS`, up to `EDITOR_VRE_BRIDGE_DUMP_RETRIES` times, then
    /// reported as failed. Between tries it sleeps until the earliest one is due.
    pub(crate) async fn refresh_all(self: &Arc<Self>, lock: &Arc<Lock>, entries: &[AllowlistEntry], run: Run) {
        let Run { demand, trigger } = run;
        let mut queue = Vec::new();
        for entry in entries {
            let started = Instant::now();
            self.now_at(Some(&entry.shortcode));
            if self.refresh_guarded(lock, entry, demand, trigger, None, started).await.is_err() {
                self.requeue(&mut queue, entry, trigger, 0, started);
            }
        }
        while let Some(earliest) = queue.iter().map(|waiting| waiting.not_before).min() {
            self.now_at(None);
            self.sleep_until(earliest).await;
            let now = self.clock.now();
            let (due, later): (Vec<_>, Vec<_>) = queue.into_iter().partition(|waiting| waiting.not_before <= now);
            queue = later;
            for waiting in due {
                self.now_at(Some(&waiting.entry.shortcode));
                if self
                    .refresh_guarded(lock, waiting.entry, demand, trigger, None, waiting.started)
                    .await
                    .is_err()
                {
                    self.requeue(&mut queue, waiting.entry, trigger, waiting.retries + 1, waiting.started);
                }
            }
        }
    }

    /// Queues a busy project for its next retry, or reports it failed once it has had them all.
    fn requeue<'a>(
        &self,
        queue: &mut Vec<Waiting<'a>>,
        entry: &'a AllowlistEntry,
        trigger: Trigger,
        retries: u64,
        started: Instant,
    ) {
        if retries >= self.settings.dump_retries {
            self.give_up(entry, trigger, None, started);
            return;
        }
        let Some(not_before) = self.later_by(self.settings.dump_retry) else {
            error!(project = %entry.shortcode, "the retry time is out of the clock's range");
            self.give_up(entry, trigger, None, started);
            return;
        };
        warn!(project = %entry.shortcode, retries, "the dump slot is busy; the project is tried again later");
        queue.push(Waiting { entry, not_before, retries, started });
    }
}
