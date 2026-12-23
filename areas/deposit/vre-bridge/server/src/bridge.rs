//! [`VreBridge`]: what `deposit-server` builds from its configuration, starts once, and calls for
//! the operator's refresh.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::{fmt, io};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use opentelemetry::metrics::Meter;
use shared_names::is_shortcode;
use tokio::time::Instant;
use tracing::{error, info, warn};
use vre_bridge_client::{Server, ServiceIdentity, Timeouts, DUMP_DIR_PREFIX};
use vre_bridge_core::{
    Allowlist, AllowlistEntry, Applied, Delta, Demand, Difference, FailureReason, Outcome, Overrides, OverridesSetting,
    RawSettings, Refusal, ServerId, ServerSettings, Settings, FILE_MAPPING,
};
use vre_bridge_ports::Principal;
use vre_bridge_store::history::{EventKey, History, Trigger};
use vre_bridge_store::{is_swept, Lock, Online, RecoveryReport, Subtrees};

use crate::activity::Current;
use crate::expiry::{expire_every, EXPIRE_EVERY};
use crate::history::{HistoryReport, HistoryState, Reports};
use crate::ledger::{Ledgered, ProjectLedger};
use crate::report::{observe_active, OtelReport};
use crate::schedule::time_zone;
use crate::space::{observe_locations, sample_every, Spaces, SAMPLE_EVERY};
use crate::withhold::{spawn, spawn_blocking};
use crate::{schedule, sweep_dump_dirs, Busy, Clock, RefreshReport, Refresher, Report, SystemClock, Vre};

/// The operator's refresh's exit status when the bridge is not configured or the project is not
/// on the allowlist (`EX_USAGE`).
pub const EXIT_UNUSABLE: u8 = 64;

/// The operator's refresh's exit status when the lock is held, by a nightly run or another
/// refresh (`EX_TEMPFAIL`): try again once it has ended.
pub const EXIT_LOCKED: u8 = 75;

/// How long the operator's refresh waits for its history row to be written before it exits, and
/// the start waits for its history writes before reading the history.
pub(crate) const FLUSH_BOUND: std::time::Duration = std::time::Duration::from_secs(2);

/// Why the bridge does nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inactive {
    /// Neither output location is set.
    NotConfigured,
    /// A configuration error: the variable it is about, and the reason, which names it and never
    /// holds a signing key but may name paths and `io::Error` text, so it goes to the log alone.
    Invalid { var: &'static str, reason: String },
    /// Building the bridge did not finish (its task panicked), so `deposit-server` serves an
    /// inactive one.
    NotBuilt,
}

const NOT_CONFIGURED: &str = "no output location is configured";
const NOT_BUILT: &str = "the VRE bridge could not be built";

/// The full reason, for the log only: a page shows [`Inactive::shown`].
impl fmt::Display for Inactive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured => f.write_str(NOT_CONFIGURED),
            Self::Invalid { reason, .. } => f.write_str(reason),
            Self::NotBuilt => f.write_str(NOT_BUILT),
        }
    }
}

impl Inactive {
    /// The reason as the status page shows it to every `staff` account: the variable and a fixed
    /// cause, never the logged reason's paths or errors.
    #[must_use]
    pub fn shown(&self) -> String {
        match self {
            Self::NotConfigured => NOT_CONFIGURED.to_owned(),
            Self::Invalid { var, .. } => format!("{var} is not valid; the log names the cause"),
            Self::NotBuilt => NOT_BUILT.to_owned(),
        }
    }
}

/// The VRE bridge of one `deposit-server` process: active with checked settings, or inactive with
/// the reason. It never stops its process: an inactive bridge does nothing, and an active one
/// logs what fails.
pub struct VreBridge {
    pub(crate) state: State,
    /// Beside the state, not in [`Active`], so an inactive bridge still has its history.
    pub(crate) history: HistoryState,
    /// Whether the page may override the allowlist (`EDITOR_VRE_BRIDGE_OVERRIDES`): off, no
    /// override route exists; on, an inactive bridge's override routes return to its page.
    pub(crate) overrides: bool,
}

#[derive(Clone)]
pub(crate) enum State {
    Active(Arc<Active>),
    Inactive(Inactive),
}

/// A VRE server as the bridge's pages may name it: its id and base URL, never its key id or key
/// file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfiguredServer {
    pub(crate) id: ServerId,
    pub(crate) base_url: String,
}

/// An active bridge's parts, shared by the start-time work, the scheduler, each nightly run and
/// the operator's refresh.
pub(crate) struct Active {
    pub(crate) refresher: Refresher,
    /// Writes [`ledger`](Self::ledger), then reports on.
    pub(crate) report: Arc<dyn Report>,
    /// What each project has online and how its last refresh ended, for the gauges and the page.
    pub(crate) ledger: ProjectLedger,
    /// What runs now, for the page; see [`Activity`](crate::activity::Activity).
    pub(crate) activity: Arc<Mutex<Current>>,
    /// The projects a skipped refresh at start left outdated, as far as none is known to match
    /// since.
    pub(crate) skipped_at_start: Mutex<Vec<String>>,
    /// The free space of each location, for the gauges and the page.
    pub(crate) spaces: Spaces,
    /// The environment's settings. Its `allowlist` is the environment's; what the bridge runs is
    /// [`allowlist`](Self::allowlist).
    pub(crate) settings: Arc<Settings>,
    /// Where the effective allowlist differs from the environment's; lost at restart.
    overrides: Mutex<Overrides>,
    pub(crate) subtrees: Subtrees,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) time_zone: TimeZone,
    /// The history every report and nightly run writes to; `None` when none is kept or it is
    /// unavailable.
    pub(crate) history: Option<History>,
    /// When this bridge was built: a history row still open from before was left by another
    /// process.
    pub(crate) built_at: Timestamp,
}

impl VreBridge {
    /// The bridge `raw` configures, inactive when no output location is set or a setting is
    /// invalid; the reason is logged. Each server's client is built here, so a rustls crypto
    /// provider must be installed first, and each signing key signs a probe token here. It reads
    /// the file system to check the paths, so it blocks: on a runtime, call it from
    /// `spawn_blocking`.
    ///
    /// Its instruments are made on `meter`, scope [`METER_SCOPE`](crate::METER_SCOPE): from the
    /// process's meter provider once that is installed, since instruments made before stay no-ops,
    /// or from a provider with no reader where nothing may be exported.
    ///
    /// `history` is the history file, `<EDITOR_DB_DIR>/`[`HISTORY_FILE`](crate::HISTORY_FILE),
    /// opened (and created) here, for an inactive bridge too; `None` keeps no history.
    #[must_use]
    pub fn from_raw(raw: RawSettings, meter: &Meter, history: Option<PathBuf>) -> Self {
        let history = HistoryState::open(history.as_deref());
        let overrides = raw.overrides_setting();
        if overrides == OverridesSetting::Unrecognised {
            warn!(
                variable = OverridesSetting::VAR,
                "EDITOR_VRE_BRIDGE_OVERRIDES is neither `on` nor empty; the page's overrides are off"
            );
        }
        let state = match Settings::parse(raw) {
            Ok(None) => State::Inactive(Inactive::NotConfigured),
            Err(e) => State::Inactive(invalid(e.var(), e.to_string())),
            Ok(Some(mut settings)) => {
                let checked = check(&mut settings).and_then(|time_zone| Ok((time_zone, build_clients(&settings)?)));
                match checked {
                    Ok((time_zone, servers)) => {
                        // `configured_servers` reads `settings.servers`: only servers with a
                        // client.
                        settings.servers.retain(|id, _| servers.contains_key(id));
                        let active = Active::new(
                            settings,
                            time_zone,
                            Arc::new(servers),
                            |ledger| Arc::new(OtelReport::new(meter, ledger)),
                            Arc::new(SystemClock),
                            history.history().cloned(),
                        );
                        observe_locations(meter, &active.spaces);
                        State::Active(Arc::new(active))
                    }
                    Err(why) => State::Inactive(why),
                }
            }
        };
        match &state {
            State::Active(_) => info!("the VRE bridge is active"),
            State::Inactive(why @ Inactive::NotConfigured) => info!(reason = %why, "the VRE bridge is inactive"),
            State::Inactive(why @ Inactive::Invalid { .. }) => {
                error!(reason = %why, "the VRE bridge is inactive: its configuration is invalid");
            }
            State::Inactive(why @ Inactive::NotBuilt) => error!(reason = %why, "the VRE bridge is inactive"),
        }
        observe_active(meter, matches!(state, State::Active(_)));
        Self { state, history, overrides: overrides.is_on() }
    }

    /// A bridge that does nothing, for `why`: what `deposit-server` serves when building one did
    /// not finish, so the bridge's pages still answer. Its history is unavailable. It reports
    /// `vre_bridge.active` at `0` on `meter`, as [`from_raw`](Self::from_raw) does for an inactive
    /// bridge.
    #[must_use]
    pub fn inactive(why: Inactive, meter: &Meter) -> Self {
        observe_active(meter, false);
        Self {
            state: State::Inactive(why),
            history: HistoryState::Unavailable,
            overrides: false,
        }
    }

    /// An active bridge over the given parts, after the same checks as [`from_raw`](Self::from_raw)
    /// but the servers'.
    #[cfg(test)]
    pub(crate) fn with_parts(
        mut settings: Settings,
        vre: Arc<dyn Vre>,
        report: Arc<dyn Report>,
        clock: Arc<dyn Clock>,
        history: HistoryState,
    ) -> Self {
        let state = match check(&mut settings) {
            Ok(time_zone) => {
                let kept = history.history().cloned();
                State::Active(Arc::new(Active::new(settings, time_zone, vre, |_| report, clock, kept)))
            }
            Err(why) => State::Inactive(why),
        };
        Self { state, history, overrides: false }
    }

    /// This bridge with its overrides on, as `EDITOR_VRE_BRIDGE_OVERRIDES=on` builds it.
    #[cfg(test)]
    pub(crate) fn with_overrides(mut self) -> Self {
        self.overrides = true;
        self
    }

    #[cfg(test)]
    pub(crate) fn active(&self) -> &Arc<Active> {
        match &self.state {
            State::Active(active) => active,
            State::Inactive(why) => panic!("the bridge is inactive: {why}"),
        }
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        matches!(self.state, State::Active(_))
    }

    /// Why the bridge does nothing; `None` when it is active.
    #[must_use]
    pub fn inactive_reason(&self) -> Option<&Inactive> {
        match &self.state {
            State::Active(_) => None,
            State::Inactive(why) => Some(why),
        }
    }

    /// Starts an active bridge in the background and returns at once; an inactive one spawns
    /// nothing. The history's rows a previous process left open are closed and the last checks
    /// and outcomes read from it, whoever holds the lock. Under the lock, if no one else holds it,
    /// the leftover dump directories are swept and the allowlisted projects recovered; then the
    /// refresh at start runs, beside the nightly schedule. The free space of each location is
    /// sampled every minute, and every minute from a minute after the start the expired replaced
    /// generations are deleted under the lock, when no one holds it. Called once, within a tokio
    /// runtime; without one it logs an error and does nothing. An inactive bridge deletes its
    /// history's rows older than 30 days, as an active one's start does, since its History page
    /// shows them too; it spawns nothing for that.
    pub fn start(&self) {
        let State::Active(active) = &self.state else {
            if let Some(history) = self.history.history() {
                history.prune(SystemClock.now());
            }
            return;
        };
        if tokio::runtime::Handle::try_current().is_err() {
            error!("the VRE bridge is started outside a tokio runtime; it does nothing");
            return;
        }
        spawn(sample_every(Arc::clone(active), SAMPLE_EVERY));
        spawn(expire_every(Arc::clone(active), EXPIRE_EVERY));
        let active = Arc::clone(active);
        spawn(async move {
            active.start_history().await;
            active.start_work(&active.allowlist()).await;
            spawn({
                let active = Arc::clone(&active);
                async move { active.start_refresh().await }
            });
            schedule::run(active).await;
        });
    }

    /// The operator's forced refresh of one allowlisted project; the exit status is the outcome's
    /// (`0` unchanged, refreshed or empty, `2` refused, `1` failed), [`EXIT_UNUSABLE`] when the
    /// bridge is inactive or the project not allowlisted, [`EXIT_LOCKED`] when the lock is held. It
    /// never waits for the lock, and a busy dump slot fails it at once. Its history row is written
    /// before it returns, or given up after [`FLUSH_BOUND`]; the exit status is the outcome's
    /// either way.
    pub async fn operator_refresh(&self, shortcode: &str) -> ExitCode {
        let active = match &self.state {
            State::Active(active) => Arc::clone(active),
            State::Inactive(why) => {
                error!(reason = %why, "the VRE bridge is inactive; nothing is refreshed");
                return ExitCode::from(EXIT_UNUSABLE);
            }
        };
        let Some(entry) = active.entry(shortcode) else {
            error!(project = ?shortcode, "the project is not on the allowlist; nothing is refreshed");
            return ExitCode::from(EXIT_UNUSABLE);
        };
        let path = active.settings.lock_file.clone();
        let lock = match spawn_blocking(move || Lock::try_acquire(&path)).await {
            Ok(Ok(Some(lock))) => lock,
            Ok(Ok(None)) => {
                warn!(
                    project = %entry.shortcode,
                    "the lock is held by a nightly run or another refresh; try again once it has ended"
                );
                return ExitCode::from(EXIT_LOCKED);
            }
            Ok(Err(e)) => {
                error!(error = %e, "the lock cannot be taken; nothing is refreshed");
                return ExitCode::from(Outcome::Failed(FailureReason::Store).exit_code());
            }
            Err(_) => {
                error!("taking the lock panicked; nothing is refreshed");
                return ExitCode::from(Outcome::Failed(FailureReason::Internal).exit_code());
            }
        };
        let started = Instant::now();
        let trigger = Trigger::Operator;
        let outcome = match active
            .refresh_guarded(&Arc::new(lock), &entry, Demand::Always, trigger, None, started)
            .await
        {
            Ok(outcome) => outcome,
            Err(Busy) => active.give_up(&entry, trigger, None, started),
        };
        if let Some(history) = active.history.clone() {
            let flushed = spawn_blocking(move || history.flush(FLUSH_BOUND)).await;
            if !matches!(flushed, Ok(true)) {
                warn!(
                    project = %entry.shortcode,
                    "the refresh's history row was not written in time; it may be missing"
                );
            }
        }
        ExitCode::from(outcome.exit_code())
    }
}

impl Active {
    /// Every refresh goes through here: in its own task, awaited and never aborted, since
    /// dropping it would release the lock while a blocking write goes on. A refresh that does not
    /// finish is reported as `Failed(Internal)`.
    ///
    /// # Errors
    ///
    /// [`Busy`] as [`Refresher::refresh`]; the caller retries or gives up.
    ///
    /// `event_key` is the history row the caller opened for this refresh: every report made here
    /// closes it, the panic's included, and so must the caller's `give_up`.
    pub(crate) async fn refresh_guarded(
        self: &Arc<Self>,
        lock: &Arc<Lock>,
        entry: &AllowlistEntry,
        demand: Demand,
        trigger: Trigger,
        event_key: Option<&EventKey>,
        started: Instant,
    ) -> Result<Outcome, Busy> {
        let refresh = spawn({
            let (active, lock, entry, key) = (Arc::clone(self), Arc::clone(lock), entry.clone(), event_key.cloned());
            async move { active.refresher.refresh(&lock, &entry, demand, trigger, key).await }
        });
        match refresh.await {
            Ok(result) => result,
            Err(join) => {
                error!(project = %entry.shortcode, panicked = join.is_panic(), "the refresh did not finish");
                let outcome = Outcome::Failed(FailureReason::Internal);
                self.report_unrefreshed(entry, outcome, trigger, event_key, started);
                Ok(outcome)
            }
        }
    }
}

impl Active {
    /// `report` is made over the bridge's ledger, and every report it receives writes that ledger
    /// first, then `report`, then the history.
    fn new(
        settings: Settings,
        time_zone: TimeZone,
        vre: Arc<dyn Vre>,
        report: impl FnOnce(&ProjectLedger) -> Arc<dyn Report>,
        clock: Arc<dyn Clock>,
        history: Option<History>,
    ) -> Self {
        let settings = Arc::new(settings);
        let ledger = ProjectLedger::default();
        let inner = report(&ledger);
        let inner: Arc<dyn Report> = match &history {
            Some(history) => Arc::new(Reports(vec![inner, Arc::new(HistoryReport(history.clone()))])),
            None => inner,
        };
        let report: Arc<dyn Report> = Arc::new(Ledgered { ledger: ledger.clone(), inner });
        let subtrees = Subtrees::new(settings.sync_dir.clone(), settings.media_dir.clone());
        Self {
            refresher: Refresher::new(
                vre,
                Arc::clone(&report),
                subtrees.clone(),
                Arc::clone(&settings),
                Arc::clone(&clock),
            ),
            report,
            ledger,
            activity: Arc::default(),
            skipped_at_start: Mutex::default(),
            spaces: Spaces::default(),
            settings,
            overrides: Mutex::default(),
            subtrees,
            built_at: clock.now(),
            clock,
            time_zone,
            history,
        }
    }

    /// The effective allowlist now: the environment's with the overrides applied. A caller that
    /// reads it more than once takes it once and keeps it, so it never sees two lists.
    pub(crate) fn allowlist(&self) -> Allowlist {
        self.overrides().applied_to(&self.settings.environment_allowlist)
    }

    /// The overrides; a poisoned lock is taken as is, since an update replaces them whole.
    fn overrides(&self) -> std::sync::MutexGuard<'_, Overrides> {
        self.overrides.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The effective allowlist and the overrides it is made of, taken together.
    pub(crate) fn effective(&self) -> (Allowlist, Overrides) {
        let overrides = self.overrides().clone();
        (overrides.applied_to(&self.settings.environment_allowlist), overrides)
    }

    /// What `delta` would do to the effective allowlist now, changing nothing: what the
    /// confirmation shows. The answer may differ by the time the member confirms.
    ///
    /// # Errors
    ///
    /// The rule `delta` breaks ([`Allowlist::apply`]).
    pub(crate) async fn check(&self, delta: &Delta) -> Result<Applied, Refusal> {
        let ships = self.ships_mapping(delta.shortcode()).await;
        self.allowlist().apply(delta, &self.settings.servers, ships)
    }

    /// Applies `delta`, `member`'s, to the effective allowlist as it is when the overrides' lock
    /// is taken, so two deltas never undo each other; a nightly run already begun keeps the list
    /// it took. Whether the delta's project ships a file mapping is read before, in
    /// `spawn_blocking`. A change is logged and written to the history with the member's account
    /// id, under the lock, so the history holds the changes in the order they were applied.
    ///
    /// # Errors
    ///
    /// The rule `delta` breaks ([`Allowlist::apply`]); nothing changes.
    pub(crate) async fn apply(&self, delta: &Delta, member: &Principal) -> Result<Applied, Refusal> {
        let ships = self.ships_mapping(delta.shortcode()).await;
        self.outdated_since_skip(self.allowlist().entries()).await;
        let mut overrides = self.overrides();
        let effective = overrides.applied_to(&self.settings.environment_allowlist);
        let from = effective
            .entries()
            .iter()
            .find(|entry| entry.shortcode == delta.shortcode())
            .map(|entry| entry.server.clone());
        let applied = effective.apply(delta, &self.settings.servers, ships)?;
        if let Applied::Changed(effective) = &applied {
            *overrides = Overrides::between(&self.settings.environment_allowlist, effective);
            self.record_override(delta, from.as_ref(), member);
        }
        Ok(applied)
    }

    /// The server the environment's allowlist lists `shortcode` with, if it lists it: what a
    /// restart returns the project to.
    pub(crate) fn environment_server(&self, shortcode: &str) -> Option<ServerId> {
        self.settings
            .environment_allowlist
            .entries()
            .iter()
            .find(|entry| entry.shortcode == shortcode)
            .map(|entry| entry.server.clone())
    }

    /// How the effective allowlist differs from the environment's under `overrides`.
    pub(crate) fn differences(&self, overrides: &Overrides) -> Vec<Difference> {
        overrides.differences(&self.settings.environment_allowlist)
    }

    /// Whether `shortcode`'s shipped inputs hold a file mapping, read in `spawn_blocking`; `false`
    /// for a malformed shortcode, which no rule lets through.
    async fn ships_mapping(&self, shortcode: &str) -> bool {
        if !is_shortcode(shortcode) {
            return false;
        }
        let (inputs, shortcode) = (self.settings.inputs_dir.clone(), shortcode.to_owned());
        // A project whose inputs could not be read is taken to ship a mapping: it needs an IIIF
        // base.
        spawn_blocking(move || ships_mapping(&inputs, &shortcode))
            .await
            .unwrap_or_else(|join| {
                error!(
                    panicked = join.is_panic(),
                    "reading whether the project ships a file mapping did not finish"
                );
                true
            })
    }

    pub(crate) fn entry(&self, shortcode: &str) -> Option<AllowlistEntry> {
        self.allowlist()
            .entries()
            .iter()
            .find(|entry| entry.shortcode == shortcode)
            .cloned()
    }

    /// The servers a project may be refreshed from: each fully configured one whose client
    /// `from_raw` built (it keeps only those in `settings.servers`), by id and base URL alone.
    pub(crate) fn configured_servers(&self) -> Vec<ConfiguredServer> {
        self.settings
            .servers
            .iter()
            .map(|(id, server)| ConfiguredServer { id: id.clone(), base_url: server.base_url.clone() })
            .collect()
    }

    /// Reports a project whose dump slot stayed busy as failed, and returns that outcome.
    pub(crate) fn give_up(
        &self,
        entry: &AllowlistEntry,
        trigger: Trigger,
        event_key: Option<&EventKey>,
        started: Instant,
    ) -> Outcome {
        let outcome = Outcome::Failed(FailureReason::Busy);
        self.report_unrefreshed(entry, outcome, trigger, event_key, started);
        outcome
    }

    pub(crate) fn report_unrefreshed(
        &self,
        entry: &AllowlistEntry,
        outcome: Outcome,
        trigger: Trigger,
        event_key: Option<&EventKey>,
        started: Instant,
    ) {
        self.report.refresh(&RefreshReport {
            project: entry.shortcode.clone(),
            server: Some(entry.server.clone()),
            outcome,
            duration: started.elapsed(),
            ended_at: self.clock.now(),
            sizes: None,
            left_out: None,
            trigger,
            event_key: event_key.cloned(),
        });
    }

    /// Tells the report what each project has online, as [`online_of`] read it. `online` names
    /// every project of the allowlist read for it; the ledger keeps no other, so the gauges stop
    /// reporting a project taken off.
    pub(crate) fn report_online(&self, online: Vec<(String, Option<Online>)>) {
        let listed: BTreeSet<&str> = online.iter().map(|(project, _)| project.as_str()).collect();
        self.ledger.keep_only(&listed);
        for (project, online) in online {
            self.report.online(&project, online);
        }
    }

    /// Returns once the clock reads `t` or later.
    pub(crate) async fn sleep_until(&self, t: Timestamp) {
        while self.clock.now() < t {
            self.clock.sleep_until(t).await;
        }
    }

    /// `d` from now; `None` past the clock's range.
    pub(crate) fn later_by(&self, d: std::time::Duration) -> Option<Timestamp> {
        self.clock.now().checked_add(SignedDuration::try_from(d).ok()?).ok()
    }

    /// The start-time work: under the lock, if no one holds it, the sweep of leftover dump
    /// directories, the recovery of every project on `allowlist` and the report of what each has
    /// online.
    async fn start_work(&self, allowlist: &Allowlist) {
        let path = self.settings.lock_file.clone();
        let work_dir = self.settings.work_dir.clone();
        let subtrees = self.subtrees.clone();
        let shortcodes = allowlist.shortcodes();
        let clock = Arc::clone(&self.clock);
        let done = spawn_blocking(move || {
            let Some(_lock) = Lock::try_acquire(&path)? else {
                return Ok(None);
            };
            sweep_and_log(&work_dir);
            let recovered = subtrees.recover(&shortcodes, clock.now());
            let online = online_of(&subtrees, shortcodes);
            Ok::<_, vre_bridge_store::StoreError>(Some((recovered, online)))
        })
        .await;
        match done {
            Ok(Ok(Some((recovered, online)))) => {
                log_recovery(&recovered);
                self.report_online(online);
            }
            Ok(Ok(None)) => warn!("the lock is held elsewhere; the start-time sweep and recovery are skipped"),
            Ok(Err(e)) => error!(error = %e, "the lock cannot be taken; the start-time sweep and recovery are skipped"),
            Err(join) => error!(panicked = join.is_panic(), "the start-time sweep and recovery did not finish"),
        }
    }
}

/// Whether project `shortcode` ships a file mapping in `inputs`. Blocking.
fn ships_mapping(inputs: &Path, shortcode: &str) -> bool {
    std::fs::symlink_metadata(inputs.join(shortcode).join(FILE_MAPPING)).is_ok()
}

/// Deletes the leftover dump directories in `work_dir`; the caller holds the lock. Blocking.
pub(crate) fn sweep_and_log(work_dir: &Path) {
    match sweep_dump_dirs(work_dir) {
        Ok(0) => {}
        Ok(swept) => warn!(swept, "leftover dump directories deleted from the work directory"),
        Err(e) => error!(error = %e, "sweeping the work directory failed"),
    }
}

/// What each of `shortcodes` has online, in their order; the caller holds the lock. Blocking.
pub(crate) fn online_of(subtrees: &Subtrees, shortcodes: Vec<String>) -> Vec<(String, Option<Online>)> {
    shortcodes
        .into_iter()
        .map(|shortcode| {
            let online = subtrees.online(&shortcode);
            (shortcode, online)
        })
        .collect()
}

pub(crate) fn log_recovery(report: &RecoveryReport) {
    if report.deleted_generations > 0 {
        info!(
            deleted_generations = report.deleted_generations,
            "recovery deleted generations no token names"
        );
    }
    for (project, e) in &report.failed {
        error!(project = %project, error = %e, "recovering the project failed");
    }
}

const SYNC_DIR: &str = "EDITOR_VRE_BRIDGE_SYNC_DIR";
const MEDIA_DIR: &str = "EDITOR_VRE_BRIDGE_MEDIA_DIR";
const WORK_DIR: &str = "EDITOR_VRE_BRIDGE_WORK_DIR";
const LOCK_FILE: &str = "EDITOR_VRE_BRIDGE_LOCK_FILE";
const TIME_ZONE: &str = "EDITOR_VRE_BRIDGE_TIME_ZONE";
const SIGNING_KEY_FILES: &str = "EDITOR_VRE_BRIDGE_SIGNING_KEY_FILES";
const SERVERS: &str = "EDITOR_VRE_BRIDGE_SERVERS";
const IIIF_BASES: &str = "EDITOR_VRE_BRIDGE_IIIF_BASES";

fn invalid(var: &'static str, reason: String) -> Inactive {
    Inactive::Invalid { var, reason }
}

/// The checks `Settings::parse` leaves to the bridge: the time zone, which it returns; an IIIF
/// base for each server from which a project ships a file mapping; and the work directory and lock
/// file outside both output locations, neither a symlink, and no output location where the sweep
/// of the work directory would delete it. Paths are compared after `canonicalize`, so both output
/// locations and the work directory must exist; the settings keep the canonical work directory and
/// lock file, so a symlink placed later changes neither.
fn check(settings: &mut Settings) -> Result<TimeZone, Inactive> {
    let time_zone = time_zone(&settings.time_zone)
        .ok_or_else(|| invalid(TIME_ZONE, format!("{TIME_ZONE} is not an IANA time zone name")))?;
    let inputs = settings.inputs_dir.clone();
    settings
        .check_iiif_bases(|shortcode| ships_mapping(&inputs, shortcode))
        .map_err(|e| invalid(e.var(), e.to_string()))?;

    let resolve = |var: &'static str, path: &Path| {
        path.canonicalize()
            .map_err(|e| invalid(var, format!("{var} {} cannot be resolved: {e}", path.display())))
    };
    let roots = [
        (SYNC_DIR, resolve(SYNC_DIR, &settings.sync_dir)?),
        (MEDIA_DIR, resolve(MEDIA_DIR, &settings.media_dir)?),
    ];

    for (var, path) in [(WORK_DIR, &settings.work_dir), (LOCK_FILE, &settings.lock_file)] {
        if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(invalid(var, format!("{var} {} is a symlink", path.display())));
        }
    }
    let work_dir = resolve(WORK_DIR, &settings.work_dir)?;
    let lock_file = resolve_file(&settings.lock_file).map_err(|e| {
        invalid(
            LOCK_FILE,
            format!("{LOCK_FILE} {} cannot be resolved: {e}", settings.lock_file.display()),
        )
    })?;

    for (var, path) in [(WORK_DIR, &work_dir), (LOCK_FILE, &lock_file)] {
        if let Some((root_var, _)) = roots.iter().find(|(_, root)| path.starts_with(root)) {
            return Err(invalid(var, format!("{var} is at or below the output location {root_var}")));
        }
    }
    let kept = roots.iter().map(|(var, path)| (*var, path)).chain([(LOCK_FILE, &lock_file)]);
    for (var, path) in kept {
        if is_swept(&work_dir, DUMP_DIR_PREFIX, path) {
            return Err(invalid(
                var,
                format!("{var} lies in a {WORK_DIR} entry named {DUMP_DIR_PREFIX}*, which the sweep deletes"),
            ));
        }
    }
    settings.work_dir = work_dir;
    settings.lock_file = lock_file;
    Ok(time_zone)
}

/// `path` canonicalized; a file that does not exist yet by its parent directory.
fn resolve_file(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
            let parent = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent,
                _ => Path::new("."),
            };
            Ok(parent.canonicalize()?.join(name))
        }
        resolved => resolved,
    }
}

/// The signing key in `path`, PEM PKCS#8. The file is read after `canonicalize` and must not lie
/// at or below an output location, whose contents are served. No error quotes the file's bytes.
fn read_signing_key(id: &ServerId, path: &Path, settings: &Settings) -> Result<String, Inactive> {
    let refused = |reason: String| {
        invalid(
            SIGNING_KEY_FILES,
            format!(
                "{SIGNING_KEY_FILES}: the key file of server `{id}`, {}, {reason}",
                path.display()
            ),
        )
    };
    let file = path
        .canonicalize()
        .map_err(|e| refused(format!("cannot be resolved: {}", e.kind())))?;
    for (var, root) in [(SYNC_DIR, &settings.sync_dir), (MEDIA_DIR, &settings.media_dir)] {
        if root.canonicalize().is_ok_and(|root| file.starts_with(root)) {
            return Err(refused(format!("is at or below the output location {var}")));
        }
    }
    std::fs::read_to_string(&file).map_err(|e| refused(format!("cannot be read: {}", e.kind())))
}

/// A client per fully configured server. Each signing key is read from its file and signs a probe
/// token here. A server the allowlist uses whose client cannot be built makes the bridge inactive
/// at start; any other is logged at warning and left out of the map.
fn build_clients(settings: &Settings) -> Result<BTreeMap<ServerId, Server>, Inactive> {
    let timeouts = Timeouts {
        connect: Timeouts::default().connect.min(settings.request_timeout),
        read: settings.request_timeout,
        request: settings.request_timeout,
        download: settings.download_timeout,
        file: settings.file_timeout,
    };
    let used: BTreeSet<&ServerId> = settings
        .environment_allowlist
        .entries()
        .iter()
        .map(|entry| &entry.server)
        .collect();
    let mut clients = BTreeMap::new();
    for (id, server) in &settings.servers {
        match build_client(id, server, settings, timeouts) {
            Ok(client) => {
                clients.insert(id.clone(), client);
            }
            Err(why) if used.contains(id) => return Err(why),
            Err(why) => warn!(server = %id, reason = %why, "a VRE server no allowlist entry uses is not offered"),
        }
    }
    Ok(clients)
}

fn build_client(
    id: &ServerId,
    server: &ServerSettings,
    settings: &Settings,
    timeouts: Timeouts,
) -> Result<Server, Inactive> {
    let key = read_signing_key(id, &server.signing_key_file, settings)?;
    let identity = ServiceIdentity::new(&settings.service_name, &server.key_id, &key)
        .map_err(|e| invalid(SIGNING_KEY_FILES, format!("{SIGNING_KEY_FILES}: the key of server `{id}`: {e}")))?;
    let client_error = |var| move |e| invalid(var, format!("the client of server `{id}`: {e}"));
    let mut client = Server::new(&server.base_url, identity, timeouts).map_err(client_error(SERVERS))?;
    if let Some(iiif_base) = &server.iiif_base {
        client = client.with_file_base(iiif_base).map_err(client_error(IIIF_BASES))?;
    }
    Ok(client)
}
