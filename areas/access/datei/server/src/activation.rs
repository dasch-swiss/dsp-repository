//! DaTEI's activation: after the host has bound its port, DaTEI asks its port for projects once
//! and builds each one's read model from empty into the read-model directory, one at a time, then
//! loads the project from the model and the name port and swaps it in (ADR-0009). The only module
//! that opens an `IrDb`.
//!
//! Every file of the directory a build makes is named after its project's Shortcode:
//! `<SC>.building.sqlite` while it builds, `<SC>.sqlite` once renamed into place, and the marker
//! `<SC>.rebuilding` while a build runs. Models are rebuilt at every start, so start-up deletes
//! every model and building file; a marker survives only when the process died during a build.

use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use datei_ports::{DateiFiles, ProjectNames, Shortcode};
use datei_store_build::files::ProjectFiles;
use datei_store_build::ir::config_doc::ConfigDoc;
use datei_store_build::ir::readonly::{JournalMode, ReadModel};
use datei_store_build::ir::{IrDb, IrError};
#[cfg(feature = "reproduction")]
use datei_store_build::rebuild::RebuildStep;
use datei_store_build::rebuild::{rebuild_with, Control, RebuildError, RebuildProgress};
use tokio::runtime::Handle;

use crate::serve::{load_project, Project, ProjectState, ServeState};

/// Failures a test injects into the activation. [`Faults::default`] injects none; outside the
/// `reproduction` variant it holds nothing.
#[derive(Debug, Clone, Default)]
pub struct Faults {
    /// From the start of this Rebuild step on, the build's writes fail.
    #[cfg(feature = "reproduction")]
    pub fail_writes_at: Option<RebuildStep>,
    /// The finished model is deleted before its read-only pool opens.
    #[cfg(feature = "reproduction")]
    pub lose_model_before_load: bool,
}

/// What one activation works with.
pub(crate) struct Activation<'a> {
    pub(crate) state: &'a ServeState,
    pub(crate) dir: &'a Path,
    pub(crate) files: &'a dyn DateiFiles,
    pub(crate) names: &'a dyn ProjectNames,
    pub(crate) shutdown: &'a AtomicBool,
    #[cfg_attr(
        not(feature = "reproduction"),
        expect(dead_code, reason = "the faults' fields exist only in the `reproduction` variant")
    )]
    pub(crate) faults: &'a Faults,
}

/// A marker that shows this many interrupted builds in a row makes its project failed.
const INTERRUPTED_BUILDS_LIMIT: u32 = 2;

impl Activation<'_> {
    /// Prepares the directory, asks the port for projects, and builds and loads each project in
    /// Shortcode order until done or shut down. Returns early, leaving every route at 503, when
    /// the directory cannot be used or the port cannot list projects.
    pub(crate) fn run(&self) {
        let Ok(runtime) = Handle::try_current() else {
            tracing::error!("DaTEI's activation runs outside a Tokio runtime; every DaTEI route answers 503");
            return;
        };
        if let Err(error) = prepare_dir(self.dir) {
            tracing::error!(
                dir = %self.dir.display(),
                error = %chain(&error),
                "DATEI_READ_MODEL_DIR cannot be used; every DaTEI route answers 503"
            );
            return;
        }
        remove_models(self.dir);
        let mut listed = match self.files.projects() {
            Ok(listed) => listed,
            Err(error) => {
                tracing::error!(
                    error = %chain(&error),
                    "DaTEI's port cannot list projects; every DaTEI route answers 503 until the next start"
                );
                return;
            }
        };
        listed.sort();
        listed.dedup();
        self.state.discovered(&listed);
        tracing::info!(project_count = listed.len(), "DaTEI listed its projects");
        for shortcode in &listed {
            if self.shutdown.load(Ordering::Relaxed) {
                tracing::info!("DaTEI's activation stops for the shutdown");
                return;
            }
            let state = self.activate_project(shortcode, &runtime);
            self.state.set(shortcode, state);
        }
    }

    /// Builds, loads and returns the state of one project. Nothing here panics: a panic in the
    /// build is caught, and the build's files and its marker are removed before the project is
    /// failed; a panic while loading fails this project alone.
    fn activate_project(&self, shortcode: &Shortcode, runtime: &Handle) -> ProjectState {
        let started = Instant::now();
        let marker = Marker::of(self.dir, shortcode);
        let attempt = match marker.read() {
            Some(found) if found.attempts >= INTERRUPTED_BUILDS_LIMIT => {
                tracing::error!(
                    project_id = %shortcode,
                    attempts = found.attempts,
                    started_unix = found.started,
                    marker = %marker.path.display(),
                    "the project's last builds were interrupted; it is not built until its marker is deleted and DaTEI restarted"
                );
                return ProjectState::Failed;
            }
            Some(found) => {
                tracing::warn!(
                    project_id = %shortcode,
                    attempts = found.attempts,
                    started_unix = found.started,
                    "the project's previous build was interrupted; it is built again"
                );
                found.attempts + 1
            }
            None => 1,
        };
        tracing::info!(project_id = %shortcode, attempt, "DaTEI builds the project's read model");
        let built = catch_unwind(AssertUnwindSafe(|| self.build(shortcode, &marker, attempt)));
        // Outside the unwound closure, so a panic in the build removes the marker too.
        marker.remove();
        let failure = match built {
            Ok(Ok(())) => None,
            Ok(Err(BuildError::Cancelled)) => {
                tracing::info!(project_id = %shortcode, "the project's build stopped for the shutdown");
                return ProjectState::Pending;
            }
            Ok(Err(error)) => Some(chain(&error)),
            Err(payload) => Some(format!("the build panicked: {}", panic_message(&*payload))),
        };
        if let Some(reason) = failure {
            tracing::error!(
                project_id = %shortcode,
                elapsed_ms = elapsed_ms(started),
                reason = %reason,
                "the project's read model could not be built; it answers 503"
            );
            return ProjectState::Failed;
        }
        if self.shutdown.load(Ordering::Relaxed) {
            return ProjectState::Pending;
        }
        let loaded = catch_unwind(AssertUnwindSafe(|| runtime.block_on(self.load(shortcode))))
            .unwrap_or_else(|payload| Err(format!("the loading panicked: {}", panic_message(&*payload))));
        match loaded {
            Ok(project) => {
                tracing::info!(project_id = %shortcode, elapsed_ms = elapsed_ms(started), "the project is ready");
                ProjectState::Ready(Arc::new(project))
            }
            Err(reason) => {
                tracing::error!(
                    project_id = %shortcode,
                    elapsed_ms = elapsed_ms(started),
                    reason = %reason,
                    "the project's read model could not be loaded; it answers 503"
                );
                ProjectState::Failed
            }
        }
    }

    /// Reads the project's configuration and layout through one `FileSource`, and builds its read
    /// model into `<SC>.building.sqlite`, renamed to `<SC>.sqlite` once finished and synced.
    fn build(&self, shortcode: &Shortcode, marker: &Marker, attempt: u32) -> Result<(), BuildError> {
        marker.write(attempt)?;
        let source = self.files.project(shortcode)?;
        let bytes = source.configuration().map_err(BuildError::ConfigurationUnreadable)?;
        let text = String::from_utf8(bytes).map_err(|_| BuildError::ConfigurationNotUtf8)?;
        let doc = ConfigDoc::parse(&text).map_err(BuildError::Configuration)?;
        if let Some(declared) = &doc.meta.shortcode {
            if declared.parse::<Shortcode>().ok().as_ref() != Some(shortcode) {
                return Err(BuildError::OtherShortcode(declared.clone()));
            }
        }
        let files = ProjectFiles::open(source)?;

        let building = self.dir.join(format!("{shortcode}.building.sqlite"));
        OpenOptions::new().write(true).create_new(true).open(&building)?;
        // Declared before the writer: locals drop in reverse order, so the writer is closed before
        // the guard deletes its files.
        let mut guard = BuildFiles { path: &building, armed: true };
        let mut db = IrDb::open(&building)?;
        let cancelled = || self.shutdown.load(Ordering::Relaxed);
        let control = Control { cancelled: Some(&cancelled), ..Control::default() };
        #[cfg(feature = "reproduction")]
        let control = Control { fail_writes_at: self.faults.fail_writes_at, ..control };
        rebuild_with(&mut db, &files, &doc, |p| log_progress(shortcode, &p), &control)?;
        db.finish()?;
        if let Some(sidecar) = sidecars(&building).into_iter().find(|p| p.exists()) {
            return Err(BuildError::SidecarRemains(sidecar));
        }
        File::open(&building)?.sync_all()?;
        let model = self.dir.join(format!("{shortcode}.sqlite"));
        fs::rename(&building, &model)?;
        guard.armed = false;
        if let Err(error) = File::open(self.dir).and_then(|dir| dir.sync_all()) {
            // A model whose rename may not survive a crash is not served.
            let _ = fs::remove_file(&model);
            return Err(error.into());
        }
        Ok(())
    }

    /// The project as the presenter serves it, from its finished model and the name port.
    async fn load(&self, shortcode: &Shortcode) -> Result<Project, String> {
        let path = self.dir.join(format!("{shortcode}.sqlite"));
        #[cfg(feature = "reproduction")]
        if self.faults.lose_model_before_load {
            fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        let db = ReadModel::open(&path, JournalMode::Rollback).await.map_err(|e| chain(&e))?;
        let hidden = self.state.is_hidden(shortcode);
        load_project(db, shortcode.clone(), self.state.base(), hidden, self.names)
            .await
            .map_err(|e| chain(&e))
    }
}

/// Why a project's build failed.
#[derive(Debug, thiserror::Error)]
enum BuildError {
    #[error("the port")]
    Port(#[from] datei_ports::PortError),
    #[error("datei.toml could not be read")]
    ConfigurationUnreadable(#[source] datei_ports::PortError),
    #[error("datei.toml is not UTF-8")]
    ConfigurationNotUtf8,
    #[error("datei.toml")]
    Configuration(#[source] IrError),
    #[error("datei.toml is for the project {0:?}")]
    OtherShortcode(String),
    #[error("the project's files")]
    Files(#[from] datei_store_build::files::ProjectFilesError),
    #[error("the Rebuild")]
    Rebuild(#[source] RebuildError),
    #[error("the shutdown cancelled the build")]
    Cancelled,
    #[error("{} remains after the model was closed", .0.display())]
    SidecarRemains(PathBuf),
    #[error("the read model")]
    Model(#[from] IrError),
    #[error("the read-model directory")]
    Io(#[from] io::Error),
}

impl From<RebuildError> for BuildError {
    fn from(error: RebuildError) -> Self {
        match error {
            RebuildError::Cancelled { .. } => BuildError::Cancelled,
            error => BuildError::Rebuild(error),
        }
    }
}

fn log_progress(shortcode: &Shortcode, progress: &RebuildProgress) {
    if let RebuildProgress::StepStarted(step) = progress {
        tracing::info!(project_id = %shortcode, step = %step, "Rebuild step");
    }
}

/// Deletes a build's file and its sidecars when dropped while armed. Never panics.
struct BuildFiles<'a> {
    path: &'a Path,
    armed: bool,
}

impl Drop for BuildFiles<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        for path in std::iter::once(self.path.to_path_buf()).chain(sidecars(self.path)) {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => tracing::warn!(path = %path.display(), error = %e, "a build file could not be deleted"),
            }
        }
    }
}

/// SQLite's sidecar files beside `path`.
fn sidecars(path: &Path) -> [PathBuf; 3] {
    ["-wal", "-shm", "-journal"].map(|suffix| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    })
}

/// `<SC>.rebuilding`: written before a build, removed when it ends.
struct Marker {
    path: PathBuf,
}

/// What a marker that survived holds.
struct Interrupted {
    attempts: u32,
    /// When the interrupted build started, in seconds since the Unix epoch; 0 when unreadable.
    started: u64,
}

impl Marker {
    fn of(dir: &Path, shortcode: &Shortcode) -> Self {
        Self { path: dir.join(format!("{shortcode}.rebuilding")) }
    }

    /// The marker a dead process left; `None` when there is none. One that cannot be read counts
    /// as one interrupted build.
    fn read(&self) -> Option<Interrupted> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(_) => return Some(Interrupted { attempts: 1, started: 0 }),
        };
        let field = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
                .and_then(|value| value.trim().parse::<u64>().ok())
        };
        Some(Interrupted {
            attempts: field("attempts").and_then(|n| u32::try_from(n).ok()).unwrap_or(1).max(1),
            started: field("started").unwrap_or(0),
        })
    }

    /// Writes the marker through a temporary file and a rename, so a marker that survived is
    /// replaced whole.
    fn write(&self, attempts: u32) -> io::Result<()> {
        let started = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut tmp = self.path.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        match fs::remove_file(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        writeln!(file, "attempts={attempts}\nstarted={started}")?;
        file.sync_all()?;
        fs::rename(&tmp, &self.path)?;
        File::open(self.path.parent().unwrap_or(Path::new(".")))?.sync_all()
    }

    fn remove(&self) {
        match fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!(marker = %self.path.display(), error = %e, "the Rebuild marker could not be deleted")
            }
        }
    }
}

/// Creates `dir` when missing and checks it is writable by writing and removing a probe file.
fn prepare_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let probe = dir.join(format!(".datei-write-probe-{}", std::process::id()));
    let _ = fs::remove_file(&probe);
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .and_then(|mut file| file.write_all(b"probe"));
    let removed = fs::remove_file(&probe);
    written.and(removed)
}

/// Deletes every top-level regular file of `dir` named as a model or a building file of a
/// Shortcode, with its sidecars; symlinks, directories and any other name are kept.
fn remove_models(dir: &Path) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!(dir = %dir.display(), error = %e, "the read-model directory could not be listed");
            return;
        }
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        // `DirEntry::file_type` does not follow a symlink.
        if !is_model_file_name(&name) || !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        if let Err(e) = fs::remove_file(entry.path()) {
            tracing::warn!(file = %name, error = %e, "a stale model file could not be deleted");
        }
    }
}

/// A [`Shortcode`], then `.sqlite` or `.building.sqlite`, then nothing or a sidecar suffix.
fn is_model_file_name(name: &str) -> bool {
    let Some((shortcode, _)) = name.split_once('.') else {
        return false;
    };
    if shortcode.parse::<Shortcode>().is_err() {
        return false;
    }
    let rest = &name[shortcode.len()..];
    let stem = ["-wal", "-shm", "-journal"]
        .iter()
        .find_map(|suffix| rest.strip_suffix(suffix))
        .unwrap_or(rest);
    stem == ".sqlite" || stem == ".building.sqlite"
}

/// `error` and each of its sources, joined by ": "; a source whose text the line already ends
/// with (an error that prints its cause and also returns it from `source()`) is not repeated.
fn chain(error: &dyn Error) -> String {
    let mut out = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let text = cause.to_string();
        if !out.ends_with(&text) {
            out.push_str(": ");
            out.push_str(&text);
        }
        source = cause.source();
    }
    out
}

/// A panic payload as text for the log: a `String` or `&str` payload, else a placeholder.
pub(crate) fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string()))
        .unwrap_or_else(|| "a panic with a payload that is not text".to_string())
}

fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use datei_store_build::rebuild::RebuildStep;

    use super::*;

    #[test]
    fn model_file_names_are_a_shortcode_with_a_model_or_building_suffix() {
        for name in [
            "083C.sqlite",
            "083C.sqlite-wal",
            "083C.sqlite-shm",
            "083C.sqlite-journal",
            "0000.building.sqlite",
            "0000.building.sqlite-wal",
        ] {
            assert!(is_model_file_name(name), "{name}");
        }
        for name in [
            "083c.sqlite",
            "083C.rebuilding",
            "083C.sqlite.bak",
            "08C.sqlite",
            "0830C.sqlite",
            "083C.sqlite-wal-shm",
            "notes.sqlite",
            "083C.Sqlite",
            "",
        ] {
            assert!(!is_model_file_name(name), "{name}");
        }
    }

    #[test]
    fn a_chain_names_each_cause_once() {
        let inner = io::Error::other("disk full");
        let outer = BuildError::Io(inner);
        assert_eq!(chain(&outer), "the read-model directory: disk full");
        let rebuild = RebuildError::Cancelled { step: RebuildStep::LoadEditions };
        assert_eq!(
            chain(&BuildError::Rebuild(rebuild)),
            "the Rebuild: the rebuild was cancelled at \"load the edition files\""
        );
    }

    #[test]
    fn a_marker_reads_back_its_attempts_and_an_unreadable_one_counts_once() {
        let dir = tempfile::tempdir().unwrap();
        let marker = Marker::of(dir.path(), &"083C".parse().unwrap());
        assert!(marker.read().is_none());
        marker.write(2).unwrap();
        let read = marker.read().unwrap();
        assert_eq!(read.attempts, 2);
        assert!(read.started > 0);
        fs::write(&marker.path, "garbage").unwrap();
        assert_eq!(marker.read().unwrap().attempts, 1);
        marker.remove();
        assert!(!marker.path.exists());
    }
}
