//! One refresh of one project: recovery, the decision, the change check, the export, the dump's
//! download and unpacking, the lift, the mapped files of a project that ships a file mapping, the
//! new generation in both subtrees, the report.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use shared_stand_in::{Generation, Provenance, ReadyToken, FILE_MANIFEST, SNAPSHOT_FILE};
use tempfile::TempDir;
use tokio::task::JoinError;
use tokio::time::Instant;
use tracing::{error, info, warn};
use vre_bridge_client::{
    private_work_dir, unpack, ClientError, DeleteOutcome, ExportStatus, ExportTrigger, FileError, DUMP_DIR_PREFIX,
};
use vre_bridge_core::{
    decide, inputs_digest, manifest_bytes, plan_files, shipped_names, AllowlistEntry, Decision, Demand, Download,
    EmptyRecord, FailureReason, FileMapping, FileValue, Outcome, RefusalReason, Running, ServerId, Settings,
    FILE_MAPPING,
};
use vre_bridge_lift::{LeftOut, LiftError, Lifted, SelectedFiles, Snapshot, Violation};
use vre_bridge_store::history::{EventKey, Trigger};
use vre_bridge_store::{
    bytes_below, free_space, new_generation_name, EmptyRecords, Lock, OnlineSizes, Space, StoreError, Subtree,
    Subtrees, TokenState, RIGHTS_RECORD,
};

use crate::empty::empty_record;
use crate::space::{lacks_space, SAMPLE_TIMEOUT};
use crate::withhold::spawn_blocking;
use crate::{Clock, LeftOutCount, LeftOutOf, RefreshReport, RefreshSizes, Report, Vre};

/// How far ahead of the bridge's clock a forced refresh's change check asks: a cutoff in the
/// future lists no resource and yields only `asOf`, since the endpoint has no paging.
const FORCED_CUTOFF_AHEAD: TimeDelta = TimeDelta::days(1);

/// The public guard's violations logged one line each; the rest are counted in the total.
const LOGGED_VIOLATIONS: usize = 50;

/// Consecutive failed status polls tolerated within the export's time limit: one dropped
/// connection does not end an export that may have run for an hour.
const STATUS_POLL_ATTEMPTS: u32 = 3;

/// A fresh generation name collides with an existing directory only by chance; drawn this often.
const GENERATION_ATTEMPTS: u32 = 3;

/// The directory in the private work directory the mapped text files are downloaded into, each
/// under its position among the downloads.
const DOWNLOADS_DIR: &str = "files";

/// Another caller's export holds the server's dump slot. Not an outcome: never reported or
/// counted; the caller retries, and once it gives up reports `Failed(FailureReason::Busy)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("another caller's export holds the dump slot")
    }
}

impl std::error::Error for Busy {}

/// Why waiting for an export ended without its end.
enum Waited {
    TimedOut,
    Client(ClientError),
}

fn left_behind(id: &str, reason: &dyn std::fmt::Display) {
    error!(export = %id, reason = %reason, "the export could not be deleted; the next refresh deletes it");
}

/// Why a refresh stopped before writing.
enum Stop {
    Busy,
    Ended(Outcome),
}

impl From<Outcome> for Stop {
    fn from(outcome: Outcome) -> Self {
        Stop::Ended(outcome)
    }
}

struct Done {
    outcome: Outcome,
    sizes: Option<RefreshSizes>,
    left_out: Option<LeftOutCount>,
}

/// The project's state when the refresh started, which the new tokens build on.
struct Start {
    running: Running,
    decision: Decision,
    previous: Option<Generation>,
    empty: bool,
}

enum LiftedDump {
    Public(Snapshot, SelectedFiles, LeftOut),
    Empty(LeftOut),
}

type LiftFn = fn(&Path) -> Result<Lifted, LiftError>;
type FreeSpaceFn = Arc<dyn Fn(&Path) -> vre_bridge_store::Result<Space> + Send + Sync>;

/// Refreshes one project at a time; its callers hold the [`Lock`].
pub struct Refresher {
    vre: Arc<dyn Vre>,
    report: Arc<dyn Report>,
    subtrees: Subtrees,
    empty: EmptyRecords,
    settings: Arc<Settings>,
    clock: Arc<dyn Clock>,
    /// `vre_bridge_lift::lift`; a test puts a panicking one here.
    lift: LiftFn,
    free_space: FreeSpaceFn,
}

impl Refresher {
    #[must_use]
    pub fn new(
        vre: Arc<dyn Vre>,
        report: Arc<dyn Report>,
        subtrees: Subtrees,
        settings: Arc<Settings>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            vre,
            report,
            subtrees,
            empty: EmptyRecords::beside(&settings.lock_file),
            settings,
            clock,
            lift: vre_bridge_lift::lift,
            free_space: Arc::new(free_space),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_lift(mut self, lift: LiftFn) -> Self {
        self.lift = lift;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_free_space(
        mut self,
        free_space: impl Fn(&Path) -> vre_bridge_store::Result<Space> + Send + Sync + 'static,
    ) -> Self {
        self.free_space = Arc::new(free_space);
        self
    }

    /// Refreshes `entry`'s project from its server; `demand` says what happens when its tokens
    /// match. `trigger` is what the report records as having started it, given by the caller, never
    /// derived from `demand`; `event_key` is the history row the caller opened for it, which the
    /// report closes. A refused or failed refresh leaves the project's tokens as they were, one
    /// that finds nothing public removes them, and every outcome is reported.
    ///
    /// The future must run to its end, never be dropped early: a blocking step, the generation's
    /// writing included, cannot be stopped, and would go on after the caller released the lock.
    /// Each wait for an export is bounded by `EDITOR_VRE_BRIDGE_EXPORT_TIMEOUT_SECS`, and a refresh
    /// may wait several times: for its own leftover export, its new one, and once more to delete
    /// it.
    ///
    /// # Errors
    ///
    /// [`Busy`] when another caller's export holds the server's dump slot; nothing is reported.
    #[tracing::instrument(skip_all, fields(project = %entry.shortcode, server = %entry.server))]
    pub async fn refresh(
        &self,
        _held: &Lock,
        entry: &AllowlistEntry,
        demand: Demand,
        trigger: Trigger,
        event_key: Option<EventKey>,
    ) -> Result<Outcome, Busy> {
        let started = Instant::now();
        let done = match self.run(entry, demand).await {
            Ok(done) => done,
            Err(Stop::Busy) => {
                info!("another caller's export holds the dump slot");
                return Err(Busy);
            }
            Err(Stop::Ended(outcome)) => Done { outcome, sizes: None, left_out: None },
        };
        self.report.refresh(&RefreshReport {
            project: entry.shortcode.clone(),
            server: Some(entry.server.clone()),
            outcome: done.outcome,
            duration: started.elapsed(),
            ended_at: self.clock.now(),
            sizes: done.sizes,
            left_out: done.left_out,
            trigger,
            event_key,
        });
        Ok(done.outcome)
    }

    #[tracing::instrument(skip_all, fields(project = %entry.shortcode, server = %entry.server))]
    pub(crate) async fn is_outdated(&self, _held: &Lock, entry: &AllowlistEntry) -> bool {
        match self.start(entry, Demand::IfChanged).await {
            Ok(start) => matches!(start.decision, Decision::Forced(_)),
            Err(_) => true,
        }
    }

    pub(crate) async fn published_matches(&self, entry: &AllowlistEntry) -> bool {
        let (subtrees, records) = (self.subtrees.clone(), self.empty.clone());
        let (inputs, entry) = (self.settings.inputs_dir.clone(), entry.clone());
        let matches = spawn_blocking(move || {
            let Ok(digest) = shipped_digest(&inputs, &inputs.join(&entry.shortcode)) else {
                return false;
            };
            let (sync, media) = subtrees.read_tokens(&entry.shortcode);
            let empty = empty_record(&records, &entry.shortcode, (&sync, &media));
            let (sync, media) = (valid(sync), valid(media));
            let running = Running::new(digest);
            let known = (sync.as_ref(), media.as_ref(), empty.as_ref());
            let decision = decide(known.0, known.1, known.2, &entry, &running, Demand::IfChanged);
            !matches!(decision, Decision::Forced(_))
        });
        matches.await.unwrap_or_else(|join| {
            error!(panicked = join.is_panic(), "comparing the project's tokens did not finish");
            false
        })
    }

    async fn run(&self, entry: &AllowlistEntry, demand: Demand) -> Result<Done, Stop> {
        let start = self.start(entry, demand).await?;
        let server = &entry.server;
        let iri = self
            .vre
            .project_iri(server, &entry.shortcode)
            .await
            .map_err(|e| client_failure("the project lookup", &e))?;

        let cutoff = match start.decision {
            Decision::Forced(reason) => {
                info!(reason = reason.as_str(), "the refresh is forced");
                self.clock.now() + FORCED_CUTOFF_AHEAD
            }
            Decision::CheckChanges { cutoff } => cutoff,
            Decision::CompareOutput => {
                info!("the project is exported to compare it with what is online");
                self.clock.now() + FORCED_CUTOFF_AHEAD
            }
        };
        let changes = self
            .vre
            .changes(server, &iri, cutoff)
            .await
            .map_err(|e| client_failure("the change check", &e))?;
        if matches!(start.decision, Decision::CheckChanges { .. }) && changes.count == 0 {
            return Ok(Done { outcome: Outcome::Unchanged, sizes: None, left_out: None });
        }
        let t = DateTime::parse_from_rfc3339(&changes.as_of)
            .map(|t| t.with_timezone(&Utc))
            .map_err(|_| {
                error!("the change check's asOf is not an RFC 3339 time");
                Outcome::Failed(FailureReason::Server)
            })?;

        let work = Arc::new(
            self.blocking("creating the private work directory", FailureReason::Internal, {
                let parent = self.settings.work_dir.clone();
                move || private_work_dir(&parent)
            })
            .await?,
        );
        let done = self.dump_and_write(entry, &iri, t, start, &work).await;
        remove_work_dir(work).await;
        done
    }

    /// Recovers the project, reads its tokens, or its empty record without any, and digests its
    /// shipped inputs. A project without its inputs directory ships none; it is looked for on every
    /// refresh.
    async fn start(&self, entry: &AllowlistEntry, demand: Demand) -> Result<Start, Stop> {
        let (sync, media, empty) = self
            .blocking("recovering the project", FailureReason::Store, {
                let (subtrees, records) = (self.subtrees.clone(), self.empty.clone());
                let shortcode = entry.shortcode.clone();
                let clock = Arc::clone(&self.clock);
                move || {
                    subtrees.recover_project(&shortcode, clock.now())?;
                    let (sync, media) = subtrees.read_tokens(&shortcode);
                    let empty = empty_record(&records, &shortcode, (&sync, &media));
                    Ok::<_, StoreError>((sync, media, empty))
                }
            })
            .await?;

        let inputs = self.settings.inputs_dir.clone();
        let dir = inputs.join(&entry.shortcode);
        let digest = self
            .blocking("digesting the shipped inputs", FailureReason::Inputs, move || {
                shipped_digest(&inputs, &dir)
            })
            .await?;

        let (sync, media) = (valid(sync), valid(media));
        let running = Running::new(digest);
        let decision = decide(sync.as_ref(), media.as_ref(), empty.as_ref(), entry, &running, demand);
        let previous = sync.map(|token| token.provenance.generation);
        Ok(Start { running, decision, previous, empty: empty.is_some() })
    }

    async fn dump_and_write(
        &self,
        entry: &AllowlistEntry,
        iri: &str,
        t: DateTime<Utc>,
        start: Start,
        work: &Arc<TempDir>,
    ) -> Result<Done, Stop> {
        let server = &entry.server;
        let id = self.start_export(server, iri).await?;
        let downloaded = self.download(server, iri, &id, work).await;
        self.delete_export(server, iri, &id).await;
        let zip = downloaded?;

        let max_unpacked = self.settings.max_unpacked_bytes;
        let (dump_dir, unpacked_bytes) = self
            .blocking("unpacking the dump", FailureReason::Dump, {
                let work = Arc::clone(work);
                let zip = zip.path.clone();
                // The zip holds `admin.nq`: gone as soon as what is needed is out of it.
                move || {
                    let unpacked = unpack(&zip, &work, max_unpacked);
                    let _ = std::fs::remove_file(&zip);
                    unpacked.map(|dump| (dump.path().to_owned(), dump.unpacked_bytes()))
                }
            })
            .await?;
        let (snapshot, selected, left_out) = match self.lift(dump_dir).await? {
            LiftedDump::Public(snapshot, selected, left_out) => (snapshot, selected, left_out),
            LiftedDump::Empty(left_out) => return self.take_offline(entry, t, start, left_out).await,
        };
        let mapped = self.mapped(entry, &selected).await?;
        let (snapshot, mapped) = match (&start.decision, &start.previous) {
            (Decision::CompareOutput, Some(online)) => {
                let compared = self.compare(entry, online.clone(), snapshot, mapped).await?;
                if compared.same {
                    info!("the export's output is what is online; nothing is replaced");
                    return Ok(Done {
                        outcome: Outcome::Unchanged,
                        sizes: None,
                        left_out: Some(LeftOutCount { of: LeftOutOf::Generation(online.clone()), left_out }),
                    });
                }
                (compared.snapshot, compared.mapped)
            }
            _ => (snapshot, mapped),
        };
        let files = match mapped {
            Some(Mapped { manifest, planned }) => {
                let (downloads, downloaded_bytes) = self.download_all(server, planned, work).await?;
                Some(Files { manifest, downloads, downloaded_bytes })
            }
            None => None,
        };
        self.check_space(entry, &snapshot, files.as_ref()).await?;

        let token = Token {
            as_of: as_of(t),
            server: server.as_str().to_owned(),
            running: start.running,
            previous: start.previous,
        };
        let (generation, sizes) = self
            .blocking("writing the generation", FailureReason::Store, {
                let (subtrees, records) = (self.subtrees.clone(), self.empty.clone());
                let shortcode = entry.shortcode.clone();
                let inputs = self.settings.inputs_dir.join(&entry.shortcode);
                let clock = Arc::clone(&self.clock);
                move || {
                    write_generation(
                        &subtrees,
                        &records,
                        &shortcode,
                        t,
                        &snapshot,
                        &inputs,
                        files.as_ref(),
                        token,
                        || clock.now(),
                    )
                }
            })
            .await?;
        Ok(Done {
            outcome: Outcome::Refreshed,
            sizes: Some(RefreshSizes {
                dump: zip.size,
                unpacked: unpacked_bytes,
                snapshot: sizes.sync,
                media: sizes.media,
            }),
            left_out: Some(LeftOutCount { of: LeftOutOf::Generation(generation), left_out }),
        })
    }

    async fn take_offline(
        &self,
        entry: &AllowlistEntry,
        t: DateTime<Utc>,
        start: Start,
        left_out: LeftOut,
    ) -> Result<Done, Stop> {
        let record = EmptyRecord {
            as_of: as_of(t),
            server: entry.server.as_str().to_owned(),
            interim_format_version: start.running.interim_format_version,
            transformation_version: start.running.transformation_version,
            inputs_digest: start.running.inputs_digest,
            left_out_resources: left_out.resources as u64,
            left_out_values: left_out.values as u64,
        };
        let (subtrees, records) = (self.subtrees.clone(), self.empty.clone());
        let shortcode = entry.shortcode.clone();
        self.blocking("taking the project offline", FailureReason::Store, move || {
            subtrees.withdraw(&shortcode)?;
            let recorded = match record.to_text() {
                Ok(text) => records.write(&shortcode, &text).map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            if let Err(e) = recorded {
                error!(project = %shortcode, error = %e, "the project is offline, but its empty record cannot be written");
            }
            Ok::<_, StoreError>(())
        })
        .await?;
        Ok(Done {
            outcome: Outcome::Empty,
            sizes: None,
            left_out: Some(LeftOutCount { of: LeftOutOf::Everything { already: start.empty }, left_out }),
        })
    }

    /// Resolves the project's file mapping, if it ships one, against the file values the lift
    /// selected.
    async fn mapped(&self, entry: &AllowlistEntry, selected: &SelectedFiles) -> Result<Option<Mapped>, Stop> {
        let inputs = self.settings.inputs_dir.join(&entry.shortcode);
        let Some((mapping, shipped)) = self
            .blocking("reading the file mapping", FailureReason::Inputs, move || read_mapping(&inputs))
            .await?
        else {
            return Ok(None);
        };
        // `from_raw` refuses a mapping without its server's IIIF base.
        let Some(iiif_base) = self.settings.servers.get(&entry.server).and_then(|s| s.iiif_base.clone()) else {
            error!("the project ships a file mapping, but its server has no IIIF base");
            return Err(Outcome::Failed(FailureReason::Internal).into());
        };
        let plan = plan_files(&mapping, &entry.shortcode, &iiif_base, &shipped, |iri| {
            let files = selected.of(iri)?.iter();
            Some(
                files
                    .map(|f| FileValue {
                        class: f.class.clone(),
                        internal_filename: f.internal_filename.clone(),
                    })
                    .collect(),
            )
        })
        .map_err(|e| {
            warn!(error = %e, "the file mapping refused the project");
            Outcome::Refused(RefusalReason::FileMapping)
        })?;

        let manifest = manifest_bytes(&plan.entries).map_err(|_| {
            error!("the file manifest cannot be serialized");
            Outcome::Failed(FailureReason::Internal)
        })?;
        Ok(Some(Mapped { manifest, planned: plan.downloads }))
    }

    async fn compare(
        &self,
        entry: &AllowlistEntry,
        online: Generation,
        snapshot: Snapshot,
        mapped: Option<Mapped>,
    ) -> Result<Compared, Stop> {
        let subtrees = self.subtrees.clone();
        let shortcode = entry.shortcode.clone();
        self.blocking("comparing with what is online", FailureReason::Store, move || {
            let manifest = mapped.as_ref().map(|mapped| mapped.manifest.as_slice());
            let same = subtrees.holds_output(&shortcode, &online, &mut snapshot.reader(), manifest);
            Ok::<_, StoreError>(Compared { same, snapshot, mapped })
        })
        .await
    }

    async fn check_space(
        &self,
        entry: &AllowlistEntry,
        snapshot: &Snapshot,
        files: Option<&Files>,
    ) -> Result<(), Stop> {
        let inputs = self.settings.inputs_dir.join(&entry.shortcode);
        let shipped = self
            .blocking("measuring the shipped inputs", FailureReason::Inputs, move || {
                if inputs.is_dir() {
                    bytes_below(&inputs)
                } else {
                    Ok(0)
                }
            })
            .await?;
        let mapped = files.map_or(0, |files| files.downloaded_bytes + files.manifest.len() as u64);
        let needed = OnlineSizes {
            sync: snapshot.size(),
            media: shipped + mapped + RIGHTS_RECORD.len() as u64,
        };
        let sample = {
            let free_space = Arc::clone(&self.free_space);
            let roots = [self.settings.sync_dir.clone(), self.settings.media_dir.clone()];
            spawn_blocking(move || roots.map(|root| free_space(&root)))
        };
        let [sync, media] = match tokio::time::timeout(SAMPLE_TIMEOUT, sample).await {
            Ok(Ok(sampled)) => sampled.map(|space| {
                space
                    .inspect_err(|e| warn!(error = %e, "the free space cannot be read; the refresh goes on unchecked"))
                    .ok()
            }),
            Ok(Err(_)) | Err(_) => {
                warn!("the free space was not read in time; the refresh goes on unchecked");
                [None, None]
            }
        };
        if lacks_space(sync, media, needed) {
            error!(
                sync_bytes = needed.sync,
                media_bytes = needed.media,
                sync_free_bytes = sync.map(|space| space.free),
                media_free_bytes = media.map(|space| space.free),
                "the new generation is larger than the free space; nothing is written"
            );
            return Err(Outcome::Failed(FailureReason::NoSpace).into());
        }
        Ok(())
    }

    /// Downloads each text file anonymously into the private work directory, under its position.
    async fn download_all(
        &self,
        server: &ServerId,
        planned: Vec<Download>,
        work: &TempDir,
    ) -> Result<(Vec<(String, PathBuf)>, u64), Stop> {
        let dir = work.path().join(DOWNLOADS_DIR);
        self.blocking("creating the download directory", FailureReason::Internal, {
            let dir = dir.clone();
            move || std::fs::create_dir(&dir)
        })
        .await?;
        let limit = self.settings.project_files_timeout;
        tokio::time::timeout(limit, self.download_each(server, planned, &dir))
            .await
            .unwrap_or_else(|_| {
                error!(
                    setting = Settings::PROJECT_FILES_TIMEOUT_VAR,
                    limit_secs = limit.as_secs_f64(),
                    "the project's file downloads did not end in time"
                );
                Err(Outcome::Failed(FailureReason::Timeout).into())
            })
    }

    async fn download_each(
        &self,
        server: &ServerId,
        planned: Vec<Download>,
        dir: &Path,
    ) -> Result<(Vec<(String, PathBuf)>, u64), Stop> {
        let (per_file, per_project) = (self.settings.max_file_bytes, self.settings.max_project_files_bytes);
        let mut downloads = Vec::with_capacity(planned.len());
        let mut total = 0;
        for (index, download) in planned.into_iter().enumerate() {
            let into = dir.join(index.to_string());
            let left = per_project.saturating_sub(total);
            match self.vre.download_file(server, &download.url, &into, per_file.min(left)).await {
                Ok(size) => {
                    total += size;
                    downloads.push((download.stored, into));
                }
                Err(FileError::Refused(status)) => {
                    warn!(status, "an anonymous file download was refused: the file is not public");
                    return Err(Outcome::Refused(RefusalReason::Unauthorized).into());
                }
                Err(FileError::Failed(ClientError::TooLarge { .. })) => {
                    let (setting, limit_bytes) = if left < per_file {
                        (Settings::MAX_PROJECT_FILES_BYTES_VAR, per_project)
                    } else {
                        (Settings::MAX_FILE_BYTES_VAR, per_file)
                    };
                    error!(setting, limit_bytes, "the project's files are over a size cap");
                    return Err(Outcome::Failed(FailureReason::FilesTooLarge).into());
                }
                Err(FileError::Failed(e)) => return Err(client_failure("a file download", &e)),
            }
        }
        Ok((downloads, total))
    }

    /// Triggers the export. The bridge's own leftover export in the slot is waited for, deleted
    /// and the trigger asked again, once per refresh.
    async fn start_export(&self, server: &ServerId, iri: &str) -> Result<String, Stop> {
        let trigger = |what| async move { self.vre.export(server, iri).await.map_err(|e| client_failure(what, &e)) };
        let occupant = match trigger("triggering the export").await? {
            ExportTrigger::Started { id } => return Ok(id),
            ExportTrigger::Busy => return Err(Stop::Busy),
            ExportTrigger::Occupied { id } => id,
        };
        if !self.is_own(server, iri, &occupant).await? {
            return Err(Stop::Busy);
        }
        warn!(export = %occupant, "the dump slot holds the bridge's own export; deleting it once it ends");
        let finished = self.wait_finished(server, iri, &occupant).await;
        self.delete_export(server, iri, &occupant).await;
        finished?;
        let occupant = match trigger("triggering the export again").await? {
            ExportTrigger::Started { id } => return Ok(id),
            ExportTrigger::Busy => return Err(Stop::Busy),
            ExportTrigger::Occupied { id } => id,
        };
        if !self.is_own(server, iri, &occupant).await? {
            return Err(Stop::Busy);
        }
        error!(export = %occupant, "the dump slot holds the bridge's own export again");
        Err(Outcome::Failed(FailureReason::Server).into())
    }

    /// Whether the export is the bridge's own: dsp-api answers its status only to its owner.
    async fn is_own(&self, server: &ServerId, iri: &str, id: &str) -> Result<bool, Stop> {
        let status = self
            .vre
            .export_status(server, iri, id)
            .await
            .map_err(|e| client_failure("asking for the occupying export", &e))?;
        Ok(status.is_some())
    }

    /// Waits for the export to complete, then downloads it into `work`.
    async fn download(
        &self,
        server: &ServerId,
        iri: &str,
        id: &str,
        work: &TempDir,
    ) -> Result<vre_bridge_client::DumpZip, Stop> {
        match self.wait_finished(server, iri, id).await? {
            ExportStatus::Completed => {}
            ExportStatus::Failed | ExportStatus::InProgress => {
                error!(export = %id, "the export failed on the server");
                return Err(Outcome::Failed(FailureReason::Export).into());
            }
        }
        self.vre
            .download(server, iri, id, work, self.settings.max_dump_bytes)
            .await
            .map_err(|e| client_failure("the dump download", &e))
    }

    /// [`poll_finished`](Self::poll_finished), its failure logged and turned into the outcome.
    async fn wait_finished(&self, server: &ServerId, iri: &str, id: &str) -> Result<ExportStatus, Stop> {
        self.poll_finished(server, iri, id).await.map_err(|waited| match waited {
            Waited::TimedOut => {
                let limit_secs = self.settings.export_timeout.as_secs_f64();
                error!(export = %id, limit_secs, "the export did not end in time");
                Outcome::Failed(FailureReason::Timeout).into()
            }
            Waited::Client(e) => client_failure("polling the export", &e),
        })
    }

    /// Polls every `EDITOR_VRE_BRIDGE_EXPORT_POLL_SECS` until the export is no longer in progress,
    /// for at most `EDITOR_VRE_BRIDGE_EXPORT_TIMEOUT_SECS`; a failed poll is repeated up to
    /// [`STATUS_POLL_ATTEMPTS`] times in a row. Logs only the repeated polls.
    async fn poll_finished(&self, server: &ServerId, iri: &str, id: &str) -> Result<ExportStatus, Waited> {
        let poll = async {
            let mut failures = 0;
            loop {
                match self.vre.export_status(server, iri, id).await {
                    Ok(Some(ExportStatus::InProgress)) => failures = 0,
                    Ok(Some(status)) => return Ok(status),
                    Ok(None) => return Err(Waited::Client(ClientError::ExportGone)),
                    Err(e) if is_transient(&e) && failures + 1 < STATUS_POLL_ATTEMPTS => {
                        failures += 1;
                        warn!(export = %id, error = %e, "polling the export failed; polling again");
                    }
                    Err(e) => return Err(Waited::Client(e)),
                }
                tokio::time::sleep(self.settings.export_poll).await;
            }
        };
        tokio::time::timeout(self.settings.export_timeout, poll)
            .await
            .unwrap_or(Err(Waited::TimedOut))
    }

    /// Deletes the export, so the server's dump slot is free again. A running export cannot be
    /// deleted: it is waited for once more. An export left behind is logged with its id; the next
    /// refresh's trigger finds it as its own and deletes it. The outcome is not changed.
    async fn delete_export(&self, server: &ServerId, iri: &str, id: &str) {
        match self.vre.delete_export(server, iri, id).await {
            Ok(DeleteOutcome::Deleted | DeleteOutcome::Gone) => return,
            Ok(DeleteOutcome::StillRunning) => {}
            Err(e) => return left_behind(id, &e),
        }
        warn!(export = %id, "the export is still running; deleting it once it ends");
        match self.poll_finished(server, iri, id).await {
            Ok(_) => {}
            Err(Waited::Client(ClientError::ExportGone)) => return,
            Err(Waited::Client(e)) => return left_behind(id, &e),
            Err(Waited::TimedOut) => return left_behind(id, &"it did not end in time"),
        }
        match self.vre.delete_export(server, iri, id).await {
            Ok(DeleteOutcome::Deleted | DeleteOutcome::Gone) => {}
            Ok(DeleteOutcome::StillRunning) => left_behind(id, &"it is still running"),
            Err(e) => left_behind(id, &e),
        }
    }

    /// Lifts the unpacked dump; returns the snapshot with the lift's selected file values. A
    /// refusal is logged without a value: each guard violation names an IRI, a class and a reason,
    /// a closed-world refusal only its rules and counts.
    async fn lift(&self, dump_dir: PathBuf) -> Result<LiftedDump, Stop> {
        let lift = self.lift;
        let parts = |lifted: Lifted| LiftedDump::Public(lifted.snapshot, lifted.files, lifted.left_out);
        let lifted = spawn_blocking(move || lift(&dump_dir).map(parts)).await;
        match lifted {
            Ok(Ok(lifted)) => Ok(lifted),
            Ok(Err(LiftError::Refused { violations })) => {
                log_violations(&violations);
                Err(Outcome::Refused(RefusalReason::PublicGuard).into())
            }
            Ok(Err(LiftError::NothingPublic { left_out })) => Ok(LiftedDump::Empty(left_out)),
            Ok(Err(LiftError::ClosedWorld(report))) => {
                let counts = report.counts();
                for (rule, count) in &counts {
                    warn!(rule = %rule, count, "the dump breaks the interim format");
                }
                let total: usize = counts.iter().map(|(_, count)| count).sum();
                warn!(total, "the interim format's closed world refused the project");
                Err(Outcome::Refused(RefusalReason::ClosedWorld).into())
            }
            Ok(Err(e @ LiftError::Dump(_))) => {
                error!(error = %e, "the dump cannot be lifted");
                Err(Outcome::Failed(FailureReason::Dump).into())
            }
            Ok(Err(e @ LiftError::Internal { .. })) => {
                error!(error = %e, "the lift failed");
                Err(Outcome::Failed(FailureReason::Internal).into())
            }
            Err(join) => Err(joined("the lift", &join, FailureReason::Internal)),
        }
    }

    /// Runs `f` on a blocking thread; its error, or a panic, ends the refresh as `failure`. The
    /// error is logged as it is, so it must hold no value of the dump (`LiftError` may: see
    /// `lift`).
    async fn blocking<T, E>(
        &self,
        what: &'static str,
        failure: FailureReason,
        f: impl FnOnce() -> Result<T, E> + Send + 'static,
    ) -> Result<T, Stop>
    where
        T: Send + 'static,
        E: std::fmt::Display + Send + 'static,
    {
        match spawn_blocking(f).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(e)) => {
                error!(error = %e, "{what} failed");
                Err(Outcome::Failed(failure).into())
            }
            Err(join) => Err(joined(what, &join, FailureReason::Internal)),
        }
    }
}

fn as_of(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.fZ").to_string()
}

/// What a new token records beyond its generation.
struct Token {
    as_of: String,
    server: String,
    running: Running,
    previous: Option<Generation>,
}

struct Mapped {
    manifest: Vec<u8>,
    planned: Vec<Download>,
}

struct Compared {
    same: bool,
    snapshot: Snapshot,
    mapped: Option<Mapped>,
}

/// A project's mapped files, ready to be written: the manifest's bytes, and each downloaded text
/// file's stored name and path in the private work directory.
struct Files {
    manifest: Vec<u8>,
    downloads: Vec<(String, PathBuf)>,
    downloaded_bytes: u64,
}

/// The project's file mapping and the names of its shipped inputs; `None` when it ships no
/// mapping. Blocking.
fn read_mapping(inputs: &Path) -> Result<Option<(FileMapping, Vec<String>)>, String> {
    let bytes = match std::fs::read(inputs.join(FILE_MAPPING)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{FILE_MAPPING} cannot be read: {}", e.kind())),
        Ok(bytes) => bytes,
    };
    let mapping = FileMapping::parse(&bytes).map_err(|e| e.to_string())?;
    let shipped = shipped_names(inputs).map_err(|e| e.to_string())?;
    Ok(Some((mapping, shipped)))
}

/// Writes the new generation into both subtrees and makes it current: shipped inputs, the
/// rights record, the downloaded files and the file manifest into `media`, the snapshot into
/// `sync`, streamed from its lines. An empty record is deleted before the tokens are written.
/// `now_after_rename` is the commit's clock, read once the `sync` token names the new generation.
#[allow(clippy::too_many_arguments)]
fn write_generation(
    subtrees: &Subtrees,
    records: &EmptyRecords,
    shortcode: &str,
    t: DateTime<Utc>,
    snapshot: &Snapshot,
    inputs: &Path,
    files: Option<&Files>,
    token: Token,
    now_after_rename: impl FnOnce() -> DateTime<Utc>,
) -> Result<(Generation, vre_bridge_store::Sizes), StoreError> {
    let mut attempt = 1;
    let mut writer = loop {
        match subtrees.begin(shortcode, new_generation_name(&t)?) {
            Err(StoreError::GenerationExists(_)) if attempt < GENERATION_ATTEMPTS => attempt += 1,
            begun => break begun?,
        }
    };
    if inputs.is_dir() {
        writer.copy_tree(Subtree::Media, inputs)?;
    }
    writer.write_rights_record()?;
    if let Some(files) = files {
        for (stored, path) in &files.downloads {
            writer.copy_file(Subtree::Media, stored, path)?;
        }
        writer.write(Subtree::Media, FILE_MANIFEST, &files.manifest)?;
    }
    writer.write_from(Subtree::Sync, SNAPSHOT_FILE, &mut snapshot.reader())?;
    let sizes = writer.sizes();
    let generation = writer.generation().clone();
    let ready = ReadyToken {
        provenance: Provenance {
            generation: generation.clone(),
            as_of: token.as_of,
            server: token.server,
            interim_format_version: token.running.interim_format_version,
            transformation_version: token.running.transformation_version,
            inputs_digest: token.running.inputs_digest,
        },
        previous_generation: token.previous,
    };
    records.delete(shortcode)?;
    writer.commit(&ready, now_after_rename)?;
    Ok((generation, sizes))
}

/// Deletes every leftover private work directory directly below `work_dir`, as a killed process
/// leaves them; the caller holds the [`Lock`], so no running refresh's directory goes.
///
/// # Errors
///
/// As `vre_bridge_store::sweep_work_dir`.
pub fn sweep_dump_dirs(work_dir: &Path) -> vre_bridge_store::Result<usize> {
    vre_bridge_store::sweep_work_dir(work_dir, DUMP_DIR_PREFIX)
}

/// Deletes the private work directory with the dump in it, on a blocking thread.
async fn remove_work_dir(work: Arc<TempDir>) {
    let removed = spawn_blocking(move || match Arc::try_unwrap(work) {
        Ok(dir) => dir.close(),
        // Not reached: every blocking task that held a clone has ended. The last holder's drop
        // deletes it.
        Err(_) => Ok(()),
    })
    .await;
    match removed {
        Ok(Ok(())) => {}
        Ok(Err(e)) => error!(error = %e, "deleting the private work directory failed"),
        Err(_) => error!("deleting the private work directory panicked"),
    }
}

fn shipped_digest(inputs: &Path, dir: &Path) -> Result<String, String> {
    // A wrong inputs directory fails the project rather than refreshing it without inputs.
    if !inputs.is_dir() {
        return Err(format!("the inputs directory {} is not a directory", inputs.display()));
    }
    // A missing `dir` is the empty sequence; a symlink, or anything but a directory, fails in the
    // digest.
    inputs_digest(dir).map_err(|e| e.to_string())
}

fn valid(state: TokenState) -> Option<ReadyToken> {
    match state {
        TokenState::Valid(token) => Some(token),
        TokenState::Missing | TokenState::Broken(_) => None,
    }
}

fn log_violations(violations: &[Violation]) {
    for violation in violations.iter().take(LOGGED_VIOLATIONS) {
        warn!(violation = %violation, "the public guard refuses an item");
    }
    warn!(total = violations.len(), "the public guard refused the project");
}

/// A panic's payload is not logged: it may quote the data being handled.
fn joined(what: &str, join: &JoinError, failure: FailureReason) -> Stop {
    if join.is_panic() {
        error!("{what} panicked");
    } else {
        error!("{what} was cancelled");
    }
    Outcome::Failed(failure).into()
}

/// A failed call's outcome, logged with the step. `ClientError` carries no secret and no data.
fn client_failure(step: &'static str, e: &ClientError) -> Stop {
    let outcome = client_outcome(e);
    match outcome {
        Outcome::Refused(_) => warn!(error = %e, "{step} was refused"),
        _ => error!(error = %e, "{step} failed"),
    }
    outcome.into()
}

fn client_outcome(e: &ClientError) -> Outcome {
    use FailureReason as F;
    match e {
        ClientError::Status { status: 401 | 403, .. } => Outcome::Refused(RefusalReason::Unauthorized),
        ClientError::Request { source, .. } if source.is_timeout() => Outcome::Failed(F::Timeout),
        ClientError::Request { .. } | ClientError::ShortBody { .. } => Outcome::Failed(F::Unreachable),
        ClientError::TimedOut { .. } => Outcome::Failed(F::Timeout),
        ClientError::Status { .. } | ClientError::Body { .. } | ClientError::ExportGone => Outcome::Failed(F::Server),
        ClientError::ExportFailed => Outcome::Failed(F::Export),
        ClientError::Io { .. }
        | ClientError::Zip(_)
        | ClientError::UnsafeEntry { .. }
        | ClientError::DuplicateEntry
        | ClientError::MissingData
        | ClientError::TooLarge { .. } => Outcome::Failed(F::Dump),
        ClientError::Identity(_)
        | ClientError::BaseUrl
        | ClientError::FileUrl
        | ClientError::NoCryptoProvider
        | ClientError::NoServer
        | ClientError::WorkDirMode => Outcome::Failed(F::Internal),
    }
}

/// A poll worth repeating: the transport, the server's own error, or a rate limit (`429`).
fn is_transient(e: &ClientError) -> bool {
    match e {
        ClientError::Request { .. } => true,
        ClientError::Status { status, .. } => *status >= 500 || *status == 429,
        _ => false,
    }
}
