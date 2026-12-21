//! The Rebuild: builds a read model from a project's files and its
//! configuration document, into a database that is empty.
//!
//! The engine reads the files only through [`ProjectFiles`]. Creating the
//! database file, and swapping it into place, belong to the caller.
//!
//! Six steps run in order. Steps 1 to 4 share one lifecycle transaction;
//! step 5 builds the search index and the fields in a transaction each,
//! and step 6 prepares the navigation in one. [`rebuild_with`] asks its
//! [`Control`] before each step and between the units of work inside it
//! (each file, view, chunk, index or batch of rows), so the [`Control`] can stop a
//! build within a step; the step's transaction is rolled back.

use std::fmt;

use crate::files::{ContentHash, FileRole, LogicalPath, ProjectFiles};
use crate::ir::cancel::Cancel;
use crate::ir::config_doc::{ApplyReport, ConfigDoc, DroppedArtefact, ProjectDoc};
use crate::ir::db::register_source_file_in_conn;
use crate::ir::lifecycle::{IrDbLifecycle, LifecycleTx};
use crate::ir::view_config::{self, DisplayUnitKind};
use crate::ir::view_files::ViewFileKind;
use crate::ir::{config_doc, driving_file, fields_index, image_map, search_index, toc, IrDb, IrError};
use crate::odd::conflict::ConflictMap;
use crate::pipeline::{self, ChunkStateReport};
use crate::viewer::nav_prepare;

/// One step of the Rebuild.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RebuildStep {
    LoadEditions,
    ApplyConfiguration,
    ComputeDerived,
    LoadArtefacts,
    BuildIndexes,
    PrepareNavigation,
}

impl RebuildStep {
    /// Every step, in the order they run.
    pub const ALL: [RebuildStep; 6] = [
        RebuildStep::LoadEditions,
        RebuildStep::ApplyConfiguration,
        RebuildStep::ComputeDerived,
        RebuildStep::LoadArtefacts,
        RebuildStep::BuildIndexes,
        RebuildStep::PrepareNavigation,
    ];
}

impl fmt::Display for RebuildStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RebuildStep::LoadEditions => "load the edition files",
            RebuildStep::ApplyConfiguration => "apply the configuration",
            RebuildStep::ComputeDerived => "compute derived state",
            RebuildStep::LoadArtefacts => "load the driving files, TOCs and image maps",
            RebuildStep::BuildIndexes => "build the search index and fields",
            RebuildStep::PrepareNavigation => "prepare the navigation",
        })
    }
}

/// Why the Rebuild stopped.
#[derive(Debug, thiserror::Error)]
pub enum RebuildError {
    /// The database held rows before the Rebuild wrote anything.
    #[error("the database is not empty: it holds source files or views")]
    NotEmpty,
    /// [`Control::cancelled`] answered `true` before `step` or inside it. The transaction `step`
    /// was writing in is rolled back; what earlier steps committed is left as it was, and the
    /// caller discards the database.
    #[error("the rebuild was cancelled at \"{step}\"")]
    Cancelled { step: RebuildStep },
    #[error("the rebuild failed at \"{step}\": {cause}")]
    Step {
        step: RebuildStep,
        #[source]
        cause: Box<StepFailure>,
    },
}

/// What failed in a step.
#[derive(Debug, thiserror::Error)]
pub enum StepFailure {
    #[error(transparent)]
    Ir(#[from] IrError),
    /// Every edition file that failed to load, in path order.
    #[error("{}", failed_editions(.0))]
    EditionsFailed(Vec<FailedEdition>),
    #[error("the driving file of view \"{view}\" (`{path}`): {problem}")]
    DrivingFile { view: String, path: LogicalPath, problem: ArtefactRefProblem },
    #[error("the TOC \"{name}\" (`{path}`): {problem}")]
    Toc { name: String, path: LogicalPath, problem: ArtefactRefProblem },
    #[error("the image map \"{name}\" (`{path}`): {problem}")]
    ImageMap {
        name: String,
        path: LogicalPath,
        #[source]
        problem: ArtefactRefProblem,
    },
    /// A searched file-driven view that names no driving file.
    #[error("the view \"{view}\" is searched and file-driven, but names no driving file")]
    SearchedViewWithoutDrivingFile { view: String },
    /// [`Control::cancelled`] answered `true`; [`rebuild_with`] reports it as
    /// [`RebuildError::Cancelled`].
    #[error("cancelled")]
    Cancelled,
}

fn failed_editions(failed: &[FailedEdition]) -> String {
    let each: Vec<String> = failed.iter().map(|f| format!("`{}` ({})", f.path, f.error)).collect();
    format!("edition files failed to load: {}", each.join("; "))
}

/// An edition file whose load rolled back.
#[derive(Debug)]
pub struct FailedEdition {
    pub path: LogicalPath,
    pub error: IrError,
}

/// Why a path the configuration names cannot be loaded.
#[derive(Debug, thiserror::Error)]
pub enum ArtefactRefProblem {
    #[error("it is not in the file layout")]
    NotInLayout,
    #[error("the file layout lists it as role `{0}`")]
    WrongRole(FileRole),
    #[error(transparent)]
    Load(Box<IrError>),
}

/// What the Rebuild is doing.
#[derive(Debug)]
pub enum RebuildProgress {
    StepStarted(RebuildStep),
    /// `done` of the `total` edition files are processed.
    EditionsLoaded {
        done: usize,
        total: usize,
    },
    Search(search_index::BuildProgress),
}

/// What the steps reported.
#[derive(Debug)]
pub struct RebuildReport {
    /// Search dimensions and groupings the project cannot hold, left out
    /// of the configuration.
    pub dropped: Vec<DroppedArtefact>,
    /// The realisation declaration's findings and diplomatic levels.
    pub realisations: config_doc::RealisationReport,
    pub chunk_state: ChunkStateReport,
    /// Each loaded driving file: its view's name and its path.
    pub driving_files: Vec<(String, LogicalPath, driving_file::LoadReport)>,
    /// Each loaded TOC: its name and its path.
    pub tocs: Vec<(String, LogicalPath, toc::LoadReport)>,
    /// Each loaded image map: its name and its path.
    pub image_maps: Vec<(String, LogicalPath, image_map::LoadReport)>,
    /// `None` when no view is searched, so the build was skipped.
    pub search: Option<search_index::BuildReport>,
    pub fields: fields_index::BuildReport,
    pub navigation: nav_prepare::PrepareReport,
}

/// How a caller steers a Rebuild run by [`rebuild_with`].
#[derive(Default)]
pub struct Control<'a> {
    /// Asked before each step and between the units of work inside it; `true` stops the Rebuild
    /// with [`RebuildError::Cancelled`]. Called often, so it must be cheap.
    pub cancelled: Option<&'a (dyn Fn() -> bool + 'a)>,
    /// Test seam: from the start of this step on, the build's connection refuses every write
    /// (`PRAGMA query_only`), so the step fails with SQLite's own write error.
    #[doc(hidden)]
    pub fail_writes_at: Option<RebuildStep>,
}

impl<'a> Control<'a> {
    /// The check a step asks inside its work.
    fn cancel(&self) -> Cancel<'a> {
        Cancel::new(self.cancelled)
    }

    /// Stops the Rebuild when cancelled.
    fn check(&self) -> Result<(), StepFailure> {
        self.cancel().check().map_err(|_| StepFailure::Cancelled)
    }

    /// At the start of `step`: cancellation, then the injected write failure.
    fn enter(&self, step: RebuildStep, conn: &rusqlite::Connection) -> Result<(), StepFailure> {
        self.check()?;
        if self.fail_writes_at == Some(step) {
            conn.execute_batch("PRAGMA query_only = ON").map_err(IrError::from)?;
        }
        Ok(())
    }
}

/// Builds the read model in `db` from the files `files` lists and the
/// configuration `doc`.
///
/// `db` must be empty: one holding a `source_files` or `views` row is
/// refused before anything is written.
pub fn rebuild(
    db: &mut IrDb,
    files: &ProjectFiles,
    doc: &ConfigDoc,
    progress: impl FnMut(RebuildProgress),
) -> Result<RebuildReport, RebuildError> {
    rebuild_with(db, files, doc, progress, &Control::default())
}

/// [`rebuild`], asking `control` before each step and between the units of work inside it.
pub fn rebuild_with(
    db: &mut IrDb,
    files: &ProjectFiles,
    doc: &ConfigDoc,
    mut progress: impl FnMut(RebuildProgress),
    control: &Control<'_>,
) -> Result<RebuildReport, RebuildError> {
    refuse_if_not_empty(db)?;

    let mut step = RebuildStep::LoadEditions;
    // A step failure that is not an `IrError` is set aside here, since the
    // transaction's closure can only fail with one. `failure` is `Some`
    // whenever the closure returned `set_aside`'s placeholder error.
    let mut failure: Option<StepFailure> = None;

    let result = db.with_lifecycle_tx(|tx| {
        if let Err(f) = control_step(&mut progress, control, step, tx.conn()) {
            return Err(set_aside(&mut failure, f));
        }
        if let Err(f) = load_editions(tx, files, &doc.project, &mut progress, control) {
            return Err(set_aside(&mut failure, f));
        }

        step = RebuildStep::ApplyConfiguration;
        if let Err(f) = control_step(&mut progress, control, step, tx.conn()) {
            return Err(set_aside(&mut failure, f));
        }
        let ApplyReport { dropped, realisations } = config_doc::apply_config(tx, &doc.meta.project_id, doc)?;

        step = RebuildStep::ComputeDerived;
        if let Err(f) = control_step(&mut progress, control, step, tx.conn()) {
            return Err(set_aside(&mut failure, f));
        }
        pipeline::rebuild_project_derived_with(tx, control.cancel())?;
        let chunk_state = pipeline::reapply_chunk_state_with(tx, doc, control.cancel())?;

        step = RebuildStep::LoadArtefacts;
        if let Err(f) = control_step(&mut progress, control, step, tx.conn()) {
            return Err(set_aside(&mut failure, f));
        }
        let artefacts = match load_artefacts(tx, files, doc, control) {
            Ok(artefacts) => artefacts,
            Err(f) => return Err(set_aside(&mut failure, f)),
        };
        Ok((dropped, realisations, chunk_state, artefacts))
    });
    let (dropped, realisations, chunk_state, LoadedArtefacts { driving_files, tocs, image_maps }) = match result {
        Ok(done) => done,
        Err(e) => return Err(step_error(step, failure.unwrap_or(StepFailure::Ir(e)))),
    };

    step = RebuildStep::BuildIndexes;
    let at_step = |e: IrError| step_error(RebuildStep::BuildIndexes, StepFailure::Ir(e));
    control_step(&mut progress, control, step, db.conn()).map_err(|f| step_error(step, f))?;
    let searched = search_index::has_searched_view(db.conn()).map_err(at_step)?;
    let search = if searched {
        let progress = |p| progress(RebuildProgress::Search(p));
        Some(search_index::build_with(db, progress, control.cancel()).map_err(at_step)?)
    } else {
        None
    };
    let fields = fields_index::build_with(db, |_| {}, control.cancel()).map_err(at_step)?;

    step = RebuildStep::PrepareNavigation;
    control_step(&mut progress, control, step, db.conn()).map_err(|f| step_error(step, f))?;
    let navigation =
        nav_prepare::prepare_with(db, control.cancel()).map_err(|e| step_error(step, StepFailure::Ir(e)))?;

    Ok(RebuildReport {
        dropped,
        realisations,
        chunk_state,
        driving_files,
        tocs,
        image_maps,
        search,
        fields,
        navigation,
    })
}

/// Reports `step` as started and asks `control` whether it may run.
fn control_step(
    progress: &mut impl FnMut(RebuildProgress),
    control: &Control<'_>,
    step: RebuildStep,
    conn: &rusqlite::Connection,
) -> Result<(), StepFailure> {
    progress(RebuildProgress::StepStarted(step));
    control.enter(step, conn)
}

fn step_error(step: RebuildStep, failure: StepFailure) -> RebuildError {
    match failure {
        StepFailure::Cancelled | StepFailure::Ir(IrError::BuildCancelled) => RebuildError::Cancelled { step },
        failure => RebuildError::Step { step, cause: Box::new(failure) },
    }
}

fn set_aside(slot: &mut Option<StepFailure>, failure: StepFailure) -> IrError {
    *slot = Some(failure);
    IrError::Invariant("the rebuild step failure is carried aside")
}

fn refuse_if_not_empty(db: &IrDb) -> Result<(), RebuildError> {
    let present: bool = db
        .conn()
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM source_files) OR EXISTS (SELECT 1 FROM views)",
            [],
            |r| r.get(0),
        )
        .map_err(|e| RebuildError::Step {
            step: RebuildStep::LoadEditions,
            cause: Box::new(StepFailure::Ir(IrError::Sqlite(e))),
        })?;
    if present {
        return Err(RebuildError::NotEmpty);
    }
    Ok(())
}

/// Step 1: registers the edition, ODD and CSS files in path order, as an
/// upload does, and loads each edition with the document's settings.
fn load_editions(
    tx: &mut LifecycleTx<'_>,
    files: &ProjectFiles,
    project: &ProjectDoc,
    progress: &mut impl FnMut(RebuildProgress),
    control: &Control<'_>,
) -> Result<(), StepFailure> {
    let mut entries: Vec<_> = files
        .layout()
        .all()
        .filter(|e| matches!(e.role, FileRole::Edition | FileRole::Odd | FileRole::Css))
        .collect();
    entries.sort_by(|a, b| a.path.cmp(&b.path));

    let models =
        crate::odd::load_odd_models(files, entries.iter().filter(|e| e.role == FileRole::Odd).map(|e| &e.path))
            .map_err(IrError::from)?;
    let processing_model = if models.is_empty() {
        None
    } else {
        Some(crate::odd::merge_models(models))
    };
    let extractors = crate::odd::extractors(project.publisher_levels);
    let conflict_map = ConflictMap::default();

    let total = entries.iter().filter(|e| e.role == FileRole::Edition).count();
    let mut done = 0;
    let mut failed = Vec::new();
    for entry in entries {
        control.check()?;
        let path = &entry.path;
        if entry.role == FileRole::Edition {
            let xml = files.read_text(path).map_err(IrError::from)?;
            let loaded = tx.with_savepoint("edition", |conn| {
                let id = register_source_file_in_conn(conn, path, path.as_str(), ViewFileKind::Tei)?;
                crate::ir::load::load_in_conn_ex(
                    conn,
                    id,
                    &xml,
                    &project.pointer_config,
                    &project.whitespace_config,
                    &conflict_map,
                    processing_model.as_ref(),
                    &extractors,
                    control.cancel(),
                )?;
                Ok(())
            });
            match loaded {
                Err(IrError::BuildCancelled) => return Err(StepFailure::Cancelled),
                Err(error) => failed.push(FailedEdition { path: path.clone(), error }),
                Ok(()) => {}
            }
            done += 1;
            progress(RebuildProgress::EditionsLoaded { done, total });
            continue;
        }
        // An ODD or CSS is not loaded, so nothing else stamps its hash.
        let hash = ContentHash::of(&files.read(path).map_err(IrError::from)?);
        let kind = if entry.role == FileRole::Odd {
            ViewFileKind::Odd
        } else {
            ViewFileKind::Css
        };
        let id = register_source_file_in_conn(tx.conn(), path, path.as_str(), kind).map_err(StepFailure::from)?;
        tx.conn()
            .execute(
                "UPDATE source_files SET content_hash = ?1 WHERE id = ?2",
                rusqlite::params![hash.to_string(), id.0],
            )
            .map_err(IrError::from)?;
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(StepFailure::EditionsFailed(failed))
    }
}

/// What step 4 loaded, each artefact with its name and path.
struct LoadedArtefacts {
    driving_files: Vec<(String, LogicalPath, driving_file::LoadReport)>,
    tocs: Vec<(String, LogicalPath, toc::LoadReport)>,
    image_maps: Vec<(String, LogicalPath, image_map::LoadReport)>,
}

/// Step 4: loads each view's driving file, then the panel TOCs and the
/// landing TOC, then the image maps.
fn load_artefacts(
    tx: &mut LifecycleTx<'_>,
    files: &ProjectFiles,
    doc: &ConfigDoc,
    control: &Control<'_>,
) -> Result<LoadedArtefacts, StepFailure> {
    let mut driving_files = Vec::new();
    let mut tocs = Vec::new();
    let mut image_maps = Vec::new();
    let check = |path: &LogicalPath, role: FileRole| match files.layout().by_path(path) {
        None => Err(ArtefactRefProblem::NotInLayout),
        Some(e) if e.role != role => Err(ArtefactRefProblem::WrongRole(e.role)),
        Some(_) => Ok(()),
    };

    for view in &doc.views {
        control.check()?;
        let view_id = crate::ir::db::find_view_id_by_name_in_conn(tx.conn(), &view.name)?
            .expect("apply_config created every view of the document");
        let file_driven = view_config::resolve_display_unit_kind(tx.conn(), view_id)? == DisplayUnitKind::FileDriven;
        let Some(path) = &view.driving_file else {
            if file_driven && !view_config::resolve_search_excluded(tx.conn(), view_id)? {
                return Err(StepFailure::SearchedViewWithoutDrivingFile { view: view.name.clone() });
            }
            continue;
        };
        let at = |problem| StepFailure::DrivingFile { view: view.name.clone(), path: path.clone(), problem };
        check(path, FileRole::DrivingFile).map_err(&at)?;
        let xml = files.read_text(path).map_err(IrError::from)?;
        let report = pipeline::load_driving_file(tx, view_id, path.as_str(), &xml)
            .map_err(|e| at(ArtefactRefProblem::Load(Box::new(e))))?;
        driving_files.push((view.name.clone(), path.clone(), report));
    }

    let (landing, panel): (Vec<_>, Vec<_>) = doc.project.tocs.iter().partition(|t| t.role == toc::TocRole::Landing);
    for t in panel.into_iter().chain(landing) {
        control.check()?;
        let at = |problem| StepFailure::Toc { name: t.name.clone(), path: t.path.clone(), problem };
        check(&t.path, FileRole::Toc).map_err(&at)?;
        let xml = files.read_text(&t.path).map_err(IrError::from)?;
        let report = toc::load(tx.conn(), &t.name, t.role, t.path.as_str(), &xml)
            .map_err(|e| at(ArtefactRefProblem::Load(Box::new(e))))?;
        tocs.push((t.name.clone(), t.path.clone(), report));
    }

    for m in &doc.project.image_maps {
        control.check()?;
        let at = |problem| StepFailure::ImageMap { name: m.name.clone(), path: m.path.clone(), problem };
        check(&m.path, FileRole::ImageMap).map_err(&at)?;
        let report = image_map::load(tx.conn(), files, &m.name, &m.path)
            .map_err(|e| at(ArtefactRefProblem::Load(Box::new(e))))?;
        image_maps.push((m.name.clone(), m.path.clone(), report));
    }
    Ok(LoadedArtefacts { driving_files, tocs, image_maps })
}
