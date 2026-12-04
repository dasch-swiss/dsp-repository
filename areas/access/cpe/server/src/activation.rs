//! Loading the projects: what [`crate::Cpe::activate`] stores, and each re-activation of
//! [`crate::Cpe::follow`].
//!
//! Every project folder is loaded on its own, and whatever goes wrong with
//! one (a file, a port, the build, validation, a panic) is logged with its id
//! and leaves that project unavailable: its prefix answers 503, and the others
//! are served. A project with no Ready token is not there, and its prefix answers 404.
//! Nothing here returns an error or panics.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::Instant;

use cpe_ports::{ArchiveProjection, DepositedFiles, FilesError, ProjectionError, Provenance};
use cpe_store_build::hook::Hook;
use cpe_store_build::CuratedValues;
use cpe_web::project::{LoadError, Project};

use crate::discovery::{self, DiscoveredProject};
use crate::{assets, request, router, CpeConfig, ProjectOutcome, ProjectReport, ProjectSummary};

/// What `cpe-core`'s `ReservedProjectId` check is given. The id rule already refuses every id that
/// starts with `_`, and that is what keeps a project off CPE's own `_static` directory.
const RESERVED_IDS: &[&str] = &["_static"];

/// CPE once its projects are loaded: the router that serves them and lists
/// them at its root, the list a host reads, and how each project folder came out.
pub(crate) struct Activated {
    pub(crate) router: axum::Router,
    pub(crate) projects: Vec<ProjectSummary>,
    /// Every project folder's outcome, by project id.
    pub(crate) statuses: BTreeMap<String, ProjectStatus>,
}

/// How one project folder came out of an activation, with what it reported, ready to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProjectStatus {
    /// Each warning is one diagnostic, located in the config.
    Loaded {
        warnings: Vec<String>,
    },
    /// `sync` knows no such project while the place it would keep it is there: the project was
    /// removed, or never deposited. Its prefix answers 404, as a path that names no project does.
    Unknown {
        report: String,
    },
    Failed {
        report: String,
    },
}

/// Why a project did not load. The report is ready to log.
#[derive(Debug)]
pub(crate) enum NotLoaded {
    Unknown(String),
    Failed(String),
}

/// `Unknown` is only ever built on purpose.
impl From<String> for NotLoaded {
    fn from(report: String) -> Self {
        Self::Failed(report)
    }
}

/// The ids of the projects `current` served that `next` would not serve, unless `sync` no longer
/// knows them: a re-activation is stored only when this is empty. A served project whose folder is
/// gone holds it back too; the folders ship with the binary.
pub(crate) fn held_back_by(current: &Activated, next: &Activated) -> Vec<String> {
    current
        .statuses
        .iter()
        .filter(|(_, status)| matches!(status, ProjectStatus::Loaded { .. }))
        .filter(|(id, _)| {
            !matches!(
                next.statuses.get(*id),
                Some(ProjectStatus::Loaded { .. } | ProjectStatus::Unknown { .. })
            )
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// The ids of the projects `current` served that `sync` no longer knows in `next`: storing `next`
/// withdraws them. A partial or stale mount can look the same, so each is logged as a warning.
pub(crate) fn withdrawn_by(current: &Activated, next: &Activated) -> Vec<String> {
    current
        .statuses
        .iter()
        .filter(|(id, status)| {
            matches!(status, ProjectStatus::Loaded { .. })
                && matches!(next.statuses.get(*id), Some(ProjectStatus::Unknown { .. }))
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// What one project is loaded from, as its source gives it.
struct Sources {
    /// The text of the project's config.
    config: String,
    /// The name the config's diagnostics give its file.
    config_file: String,
    /// The project's narrative files, as `(bare name, content)`.
    narrative: Vec<(String, String)>,
    /// Whether `narrative` is the project's whole narrative, as
    /// `ValidationContext::narrative_files_complete` takes it.
    narrative_complete: bool,
    /// The store's SQL text.
    store_sql: String,
}

/// Every project folder with a `SHORTCODE`, loaded from the two ports: its
/// config, narrative and curation from `files`, and the snapshot of its
/// shortcode from `projection`, each asked once per project. Its hook is its
/// row in `cpe-store-build`'s table or in `hooks` (see [`hook_of`]).
pub(crate) fn from_ports(
    config: &CpeConfig,
    projection: &dyn ArchiveProjection,
    files: &dyn DepositedFiles,
    hooks: &[Hook],
) -> Activated {
    let discovery = discovery::discover_for_activation(&config.projects_dir);
    for skipped in &discovery.skipped {
        // Such a folder is not a project, so its name is answered 404 and not 503. A folder
        // without a `SHORTCODE` at all is no project folder and is not logged.
        if skipped.reason != discovery::SkipReason::NoShortcode {
            tracing::warn!(
                folder = skipped.folder.as_str(),
                reason = ?skipped.reason,
                "a project folder is not served"
            );
        }
    }
    load_all(config, discovery.projects, |discovered| {
        port_sources(projection, files, hooks, discovered)
    })
}

/// How each folder [`from_ports`] would load comes out, as [`crate::validate`] reports it, sorted
/// by folder; no router is built. A folder [`from_ports`] skips for its `SHORTCODE` or its name is
/// failed, though `serve` answers 404 for it; one with no `SHORTCODE` is no project and is left
/// out. Given `inputs`, each folder with a shortcode also gets the data-free check of its inputs.
pub(crate) fn validate(
    config: &CpeConfig,
    projection: &dyn ArchiveProjection,
    files: &dyn DepositedFiles,
    inputs: Option<&std::path::Path>,
) -> Vec<ProjectReport> {
    let discovery = discovery::discover_for_activation(&config.projects_dir);
    let mut reports: Vec<ProjectReport> = discovery
        .skipped
        .iter()
        .filter(|skipped| skipped.reason != discovery::SkipReason::NoShortcode)
        .map(|skipped| ProjectReport {
            folder: skipped.folder.clone(),
            shortcode: None,
            // A name that fails the id rule may hold a line break, which would split the report.
            outcome: ProjectOutcome::Failed {
                report: format!("{} {}", skipped.folder.escape_debug(), skipped.reason),
            },
            inputs: None,
        })
        .collect();
    let (_, mut statuses) = load_each(&discovery.projects, |discovered| {
        port_sources(projection, files, &[], discovered)
    });
    reports.extend(discovery.projects.into_iter().filter_map(|project| {
        let outcome = match statuses.remove(&project.id)? {
            ProjectStatus::Loaded { warnings } => ProjectOutcome::Served { warnings },
            ProjectStatus::Unknown { report } => ProjectOutcome::Unknown { reason: report },
            ProjectStatus::Failed { report } => ProjectOutcome::Failed { report },
        };
        let inputs = inputs
            .zip(project.shortcode.as_deref())
            .map(|(dir, code)| crate::inputs::check(dir, code));
        Some(ProjectReport {
            folder: project.id,
            shortcode: project.shortcode,
            outcome,
            inputs,
        })
    }));
    reports.sort_by(|a, b| a.folder.cmp(&b.folder));
    reports
}

/// Every project folder that holds a `data.sql`, opened from that text: test support behind
/// [`crate::Cpe::from_sql_folders`].
#[cfg(test)]
pub(crate) fn from_sql_folders(config: &CpeConfig) -> Activated {
    load_all(config, discovery::discover_sql_folders(&config.projects_dir), |discovered| {
        let config = discovered.config_source().map_err(|error| error.to_string())?;
        let narrative = discovered.narrative_contents().map_err(|error| error.to_string())?;
        let store_sql = if discovered.has_data_sql() {
            discovered.data_sql().map_err(|error| error.to_string())?
        } else {
            return Err("it has no data.sql".to_owned().into());
        };
        Ok(Sources {
            config,
            config_file: format!("{}/config.kdl", discovered.id),
            narrative,
            narrative_complete: false,
            store_sql,
        })
    })
}

/// Load each of `discovered` from what `sources` gives for it.
///
/// "Not ready" is not "not there": a project that fails is kept as unavailable, so that its
/// prefix answers 503 and not 404. An unknown project is not there: no route and no 503 is
/// kept for it, so its prefix answers as a path that names no project.
fn load_all(
    config: &CpeConfig,
    discovered: Vec<DiscoveredProject>,
    sources: impl Fn(&DiscoveredProject) -> Result<Sources, NotLoaded>,
) -> Activated {
    let (loaded, statuses) = load_each(&discovered, sources);
    let unavailable: Vec<String> = statuses
        .iter()
        .filter(|(_, status)| matches!(status, ProjectStatus::Failed { .. }))
        .map(|(id, _)| id.clone())
        .collect();
    tracing::info!(
        projects_dir = %config.projects_dir.display(),
        served = loaded.len(),
        unavailable = unavailable.len(),
        unknown = statuses.values().filter(|status| matches!(status, ProjectStatus::Unknown { .. })).count(),
        "CPE's projects are loaded"
    );
    let hidden_ids = Arc::new(hidden_ids(&config.hidden_shortcodes, &discovered, &statuses));
    let served: Vec<DiscoveredProject> = discovered
        .into_iter()
        .filter(|project| matches!(statuses.get(&project.id), Some(ProjectStatus::Loaded { .. })))
        .collect();

    let base = config.base_or_root();
    let projects = loaded
        .iter()
        .map(|project| ProjectSummary {
            id: project.id().to_owned(),
            title: project.title(&cpe_core::lang::resolve(&[], &project.config().site)).to_owned(),
            url: base.project(project.id()).home(),
        })
        .collect();
    let router = router::build(
        &loaded,
        &unavailable,
        &assets::AssetInventory::of(&served),
        request::OriginConfig::new(config.public_origin.as_deref()),
        &base,
        &hidden_ids,
    )
    // Innermost, so that every route and the fallback answer through it.
    .layer(axum::middleware::map_response(request::no_store_on_not_found))
    .layer(axum::middleware::from_fn_with_state(
        Arc::clone(&hidden_ids),
        request::robots_for_hidden_projects,
    ))
    .layer(axum::middleware::from_fn(request::resolve_request_prefs))
    .layer(axum::middleware::from_fn_with_state(
        base.clone(),
        request::report_matched_route,
    ));
    Activated { router, projects, statuses }
}

/// Load each of `discovered` on its own, a failure or a panic staying that project's: the loaded
/// projects, and every project's status by id.
fn load_each(
    discovered: &[DiscoveredProject],
    sources: impl Fn(&DiscoveredProject) -> Result<Sources, NotLoaded>,
) -> (Vec<Arc<Project>>, BTreeMap<String, ProjectStatus>) {
    let mut loaded = Vec::new();
    let mut statuses = BTreeMap::new();
    for discovered in discovered {
        let started = Instant::now();
        // A panic in a hook, the builder or an adapter must stay this project's.
        let outcome = catch_unwind(AssertUnwindSafe(|| load(discovered, &sources)))
            .unwrap_or_else(|payload| Err(format!("loading it panicked: {}", panic_message(payload.as_ref())).into()));
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        match outcome {
            Ok((project, warnings)) => {
                tracing::info!(project_id = discovered.id.as_str(), elapsed_ms, "project loaded");
                statuses.insert(discovered.id.clone(), ProjectStatus::Loaded { warnings });
                loaded.push(project);
            }
            Err(NotLoaded::Unknown(report)) => {
                // Expected on a deployment that does not release the project, so not a warning.
                tracing::info!(
                    project_id = discovered.id.as_str(),
                    shortcode = discovered.shortcode.as_deref(),
                    elapsed_ms,
                    report = report.as_str(),
                    "project is not in the archive projection; its prefix answers 404"
                );
                statuses.insert(discovered.id.clone(), ProjectStatus::Unknown { report });
            }
            Err(NotLoaded::Failed(report)) => {
                tracing::error!(
                    project_id = discovered.id.as_str(),
                    elapsed_ms,
                    report = report.as_str(),
                    "project does not load; its prefix answers 503"
                );
                statuses.insert(discovered.id.clone(), ProjectStatus::Failed { report });
            }
        }
    }
    (loaded, statuses)
}

/// The ids of the served and failed projects whose shortcode is one of `hidden_shortcodes`, in
/// any case. An unknown project is left out: under `X-Robots-Tag` its 404 would differ from any
/// other. Logs the ids, and each shortcode no folder has: a project may be listed before it is
/// deployed, and a mistyped shortcode shows here.
fn hidden_ids(
    hidden_shortcodes: &BTreeSet<String>,
    discovered: &[DiscoveredProject],
    statuses: &BTreeMap<String, ProjectStatus>,
) -> BTreeSet<String> {
    // A folder's shortcode is upper case (`cpe_ports::is_shortcode`). The host hands the set upper
    // case; upper-casing again keeps a host that does not from showing a project it meant to hide.
    let hidden_shortcodes: BTreeSet<String> = hidden_shortcodes.iter().map(|code| code.to_ascii_uppercase()).collect();
    let mut ids = BTreeSet::new();
    let mut matched = BTreeSet::new();
    for project in discovered {
        if let Some(shortcode) = project.shortcode.as_deref().filter(|code| hidden_shortcodes.contains(*code)) {
            if matches!(
                statuses.get(&project.id),
                Some(ProjectStatus::Loaded { .. } | ProjectStatus::Failed { .. })
            ) {
                ids.insert(project.id.clone());
            }
            matched.insert(shortcode);
        }
    }
    if !ids.is_empty() {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        tracing::info!(project_ids = ids.join(", ").as_str(), "hidden project ids");
    }
    for shortcode in hidden_shortcodes.iter().filter(|code| !matched.contains(code.as_str())) {
        tracing::info!(shortcode = shortcode.as_str(), "a hidden shortcode names no project folder");
    }
    ids
}

/// What a caught panic said, for the log.
pub(crate) fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("a panic without a message")
}

/// The file `name` of project `shortcode`, `None` when the project holds no such file. Any other
/// failure names the file by its place in `media`, `<shortcode>/<name>`.
fn deposited(files: &dyn DepositedFiles, shortcode: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
    match files.file(shortcode, name) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(FilesError::UnknownFile { .. }) => Ok(None),
        Err(error) => Err(format!("{shortcode}/{name}: {error}")),
    }
}

/// `bytes` of the deposited file `file` as text.
fn utf8(bytes: Vec<u8>, file: &str) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|_| format!("{file} is not valid UTF-8"))
}

/// The hook of the project with the folder name `id`: its one row in `cpe-store-build`'s table
/// and `hooks` together, `None` when neither names it. A folder with more than one row has no
/// hook to call, so the error refuses the project.
fn hook_of<'h>(id: &str, hooks: &'h [Hook]) -> Result<Option<&'h Hook>, String> {
    let built_in = cpe_store_build::hooks::HOOKS.iter().filter(|hook| hook.project == id).count();
    let host = hooks.iter().filter(|hook| hook.project == id).count();
    if built_in + host > 1 {
        return Err(format!(
            "its hook is registered twice: {built_in} row(s) in cpe-store-build's table and {host} among the host's \
             hooks name the folder {id}"
        ));
    }
    Ok(cpe_store_build::hooks::HOOKS
        .iter()
        .chain(hooks)
        .find(|hook| hook.project == id))
}

/// One project's sources from the ports. The narrative inventory is complete, so a file the
/// config names and the port does not hold is `NarrativeFileNotFound`.
///
/// The project is `Unknown` when the `sync` snapshot is `UnknownProject` and its location is there,
/// whatever the provenance: the bridge removes the `sync` token before the `media` one. Otherwise
/// the provenance both ports serve is read before anything else and again once the store is
/// built, and the four reads must be equal, or the store may mix two generations.
fn port_sources(
    projection: &dyn ArchiveProjection,
    files: &dyn DepositedFiles,
    hooks: &[Hook],
    discovered: &DiscoveredProject,
) -> Result<Sources, NotLoaded> {
    if let Some(refusal) = &discovered.refusal {
        return Err(refusal.clone().into());
    }
    let Some(shortcode) = discovered.shortcode.as_deref() else {
        return Err("its folder declares no shortcode".to_owned().into());
    };
    let before_reads = (files.provenance(shortcode), projection.provenance(shortcode));
    let snapshot = match projection.snapshot(shortcode) {
        Ok(snapshot) => snapshot,
        Err(error @ ProjectionError::UnknownProject { .. }) => {
            return Err(if projection.location_present(shortcode) {
                NotLoaded::Unknown(error.to_string())
            } else {
                format!(
                    "{error}, and the place it would keep it is missing or cannot be read: the location may be lost"
                )
                .into()
            });
        }
        Err(error) => return Err(error.to_string().into()),
    };
    let before = provenance(shortcode, before_reads)?;
    if before.0 != before.1 {
        return Err(format!(
            "the ports serve different provenance for {shortcode}: generation {} (media) and {} (sync)",
            generation(before.0.as_ref()),
            generation(before.1.as_ref()),
        )
        .into());
    }
    let config_file = format!("{shortcode}/config.kdl");
    let config = deposited(files, shortcode, "config.kdl")?
        .ok_or_else(|| format!("{config_file}: project {shortcode} deposited no config.kdl"))?;
    let config = utf8(config, &config_file)?;
    let mapping = remodel_of(&config, &config_file, shortcode)?;

    let named = cpe_core::validate::named_narratives(&config).map_err(|error| error.to_string())?;
    let mut narrative: Vec<(String, String)> = Vec::new();
    let mut asked: Vec<String> = Vec::new();
    for name in named.candidates() {
        // Validation refuses such a name as `InvalidNarrativePath`; it is never asked for. A name
        // can recur as a variant of another file, and is asked for once.
        if name.contains(['/', '\\']) || asked.contains(&name) {
            continue;
        }
        asked.push(name.clone());
        let file = format!("narrative/{name}");
        if let Some(bytes) = deposited(files, shortcode, &file)? {
            let content = utf8(bytes, &format!("{shortcode}/{file}"))?;
            narrative.push((name, content));
        }
    }

    let curation = deposited(files, shortcode, "curation.csv")?;
    if curation.is_none() && mapping.reads_curation() {
        return Err(format!(
            "{shortcode}/curation.csv: project {shortcode} deposited no curation file, and its remodel block \
             reads curated values"
        )
        .into());
    }
    let curated = match curation {
        Some(bytes) => CuratedValues::parse(&bytes, &snapshot)
            .map_err(|fault| format!("{shortcode}/curation.csv is not a valid curation file at {fault}"))?,
        None => CuratedValues::none(),
    };
    tracing::info!(
        project_id = discovered.id.as_str(),
        shortcode,
        resources = snapshot.resources.len(),
        curated_values = curated.len(),
        narrative_files = narrative.len(),
        "read from the archive projection and the deposited files"
    );
    let hook = hook_of(&discovered.id, hooks)?;
    let store = cpe_store_build::build(&snapshot, &curated, &mapping, hook).map_err(|errors| errors.to_string())?;
    let header = cpe_store_build::sql::header(&discovered.id, &mapping);
    let store_sql = cpe_store_build::sql::to_sql(&store, &mapping, &header).map_err(|error| error.to_string())?;
    let after = provenance(shortcode, (files.provenance(shortcode), projection.provenance(shortcode)))?;
    if before != after {
        return Err(format!(
            "the provenance the ports serve for {shortcode} changed while it was read: generation {} before, {} (media) \
             and {} (sync) after",
            generation(before.1.as_ref()),
            generation(after.0.as_ref()),
            generation(after.1.as_ref()),
        )
        .into());
    }
    Ok(Sources {
        config,
        config_file,
        narrative,
        narrative_complete: true,
        store_sql,
    })
}

/// The remodel block of `config`, the text of `config_file`, when it loads and declares the
/// project folder's `shortcode`; otherwise the report, ready to print.
pub(crate) fn remodel_of(
    config: &str,
    config_file: &str,
    shortcode: &str,
) -> Result<cpe_core::remodel::Remodel, String> {
    let mapping = cpe_core::validate::load_remodel(config).map_err(|error| match error {
        cpe_core::validate::ConfigLoadError::Parse(error) => format!("{config_file}: {error}"),
        cpe_core::validate::ConfigLoadError::Validation(report) => report.render(config, config_file),
    })?;
    if mapping.shortcode.as_str() != shortcode {
        return Err(format!(
            "{config_file} declares shortcode {}, but the folder's SHORTCODE is {shortcode}",
            mapping.shortcode.as_str()
        ));
    }
    Ok(mapping)
}

/// The provenance `media` and `sync` serve for `shortcode`, in that order.
fn provenance(
    shortcode: &str,
    (media, sync): (
        Result<Option<Provenance>, FilesError>,
        Result<Option<Provenance>, ProjectionError>,
    ),
) -> Result<(Option<Provenance>, Option<Provenance>), String> {
    let media = media.map_err(|error| format!("{shortcode}: the provenance of the deposited files: {error}"))?;
    let sync = sync.map_err(|error| format!("{shortcode}: the provenance of the archive projection: {error}"))?;
    Ok((media, sync))
}

/// The generation `provenance` names, for the log.
fn generation(provenance: Option<&Provenance>) -> &str {
    provenance.map_or("none", |provenance| provenance.generation.as_str())
}

/// Get one project's sources and load it, with its validation warnings rendered as lines.
fn load(
    discovered: &DiscoveredProject,
    sources: &impl Fn(&DiscoveredProject) -> Result<Sources, NotLoaded>,
) -> Result<(Arc<Project>, Vec<String>), NotLoaded> {
    let sources = sources(discovered)?;
    let narrative_files: Vec<String> = sources.narrative.iter().map(|(name, _)| name.clone()).collect();
    let asset_files = discovered.asset_files();
    let ctx = cpe_core::validate::context::ValidationContext {
        project_id: &discovered.id,
        reserved_ids: RESERVED_IDS,
        narrative_files: &narrative_files,
        narrative_files_complete: sources.narrative_complete,
        asset_files: &asset_files,
    };
    let project = match Project::load(&ctx, &sources.config, &sources.store_sql, &sources.narrative) {
        Ok(project) => project,
        // A validation report is rendered here, while the config source it points into is at hand.
        Err(LoadError::Validation(report)) => {
            return Err(report.render(&sources.config, &sources.config_file).into());
        }
        Err(other) => return Err(other.to_string().into()),
    };
    let mut warnings = Vec::new();
    for warning in project.warnings() {
        tracing::warn!(
            project_id = discovered.id.as_str(),
            kind = ?warning.kind,
            message = warning.message.as_str(),
            "validation warning"
        );
        let mut one = cpe_core::diagnostic::ValidationReport::new();
        one.push(warning.clone());
        warnings.push(one.render(&sources.config, &sources.config_file));
    }
    let project = with_routes_that_register(project).map_err(NotLoaded::from)?;
    Ok((project, warnings))
}

/// Refuse a project whose routes axum cannot register. `Router::route` panics on two routes it
/// cannot tell apart (`/books/:id` beside `/books/:name`), and validation does not rule that pair
/// out. The trial registration here runs the same code as the real one and turns the panic into a
/// refused project.
fn with_routes_that_register(project: Project) -> Result<Arc<Project>, String> {
    let project = Arc::new(project);
    catch_unwind(AssertUnwindSafe(|| {
        let _trial = router::build(
            std::slice::from_ref(&project),
            &[],
            &assets::AssetInventory::default(),
            request::OriginConfig::new(None),
            &cpe_core::url::ROOT,
            &Arc::default(),
        );
    }))
    .map_err(|_| "two of its routes are the same to the router".to_owned())?;
    Ok(project)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::{Path, PathBuf};

    use axum::http::{header, StatusCode};
    use cpe_ports::{
        ArchiveProjection, ClassIri, DataArk, FakeArchiveProjection, FakeDepositedFiles, ProjectSnapshot,
        ProjectionError, PropertyIri, Resource, ResourceIri, Value, ValueKind, DATA_ARK_PREFIX,
    };
    use cpe_store_build::hook::{Draft, Hook, Refusals};
    use media_store::LiveDepositedFiles;
    use sync_store::LiveArchiveProjection;

    use crate::discovery::DiscoveredProject;
    use crate::tests::{assert_unavailable, config_for, fixture, get};
    use crate::{Cpe, ProjectSummary};

    /// The fixture project's config, whose `remodel` block declares shortcode `0001`.
    pub(crate) const THINGS: &str = include_str!("../tests/fixtures/activation/things/config.kdl");

    /// A snapshot of project `shortcode` with one Thing, `lamp`, named `name`.
    pub(crate) fn snapshot(shortcode: &str, name: &str) -> ProjectSnapshot {
        ProjectSnapshot {
            shortcode: shortcode.to_owned(),
            resources: vec![Resource {
                iri: ResourceIri(format!("http://rdfh.ch/{shortcode}/lamp")),
                ark: DataArk(format!("{DATA_ARK_PREFIX}{shortcode}/lamp")),
                class: ClassIri("http://www.knora.org/ontology/0001/things#Thing".to_owned()),
                label: name.to_owned(),
                values: vec![Value {
                    property: PropertyIri("http://www.knora.org/ontology/0001/things#hasName".to_owned()),
                    uuid: Some("v1".to_owned()),
                    kind: ValueKind::Text { text: name.to_owned(), lang: None },
                }],
                file: None,
                part_of: Vec::new(),
                seqnum: None,
                annotation: None,
            }],
            list_nodes: Vec::new(),
        }
    }

    /// A projects folder with one project per `(id, shortcode)`, each a folder holding its
    /// `SHORTCODE`.
    pub(crate) fn projects(projects: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("a temporary directory");
        for (id, shortcode) in projects {
            let dir = root.path().join(id);
            std::fs::create_dir(&dir).expect("the project folder is created");
            std::fs::write(dir.join("SHORTCODE"), format!("{shortcode}\n")).expect("SHORTCODE is written");
        }
        root
    }

    /// Deposited files holding each `(shortcode, config)` as that project's `config.kdl`.
    pub(crate) fn configs(configs: &[(&str, &str)]) -> FakeDepositedFiles {
        configs
            .iter()
            .fold(FakeDepositedFiles::default(), |files, (shortcode, config)| {
                files.with_file(shortcode, "config.kdl", *config)
            })
    }

    /// The one project of a projects folder whose folder `things` declares `shortcode`, as
    /// activation discovers it.
    fn discovered(shortcode: &str) -> (tempfile::TempDir, DiscoveredProject) {
        let root = projects(&[("things", shortcode)]);
        let project = crate::discovery::discover_for_activation(root.path())
            .projects
            .pop()
            .expect("the folder is a project");
        (root, project)
    }

    /// The fixture config under another shortcode.
    pub(crate) fn things_of(shortcode: &str) -> String {
        let config = THINGS.replace("shortcode \"0001\"", &format!("shortcode \"{shortcode}\""));
        assert_ne!(config, THINGS, "the fixture declares shortcode 0001");
        config
    }

    /// The fixture config under `shortcode`, with `body` as its home page's body.
    fn things_with_home(shortcode: &str, body: &str) -> String {
        let things = if shortcode == "0001" {
            THINGS.to_owned()
        } else {
            things_of(shortcode)
        };
        let config = things.replace(
            "page id=\"home\" route=\"/\"\n",
            &format!("page id=\"home\" route=\"/\" {{\n{body}\n}}\n"),
        );
        assert!(config.contains(body), "the fixture has a home page without a body");
        config
    }

    /// The fixture config under `shortcode`, with a home page that shows `home.md`.
    pub(crate) fn things_with_narrative(shortcode: &str) -> String {
        things_with_home(shortcode, "    narrative file=\"home.md\"")
    }

    /// `uri` answered by `router`, which the test took from a `Cpe` earlier.
    async fn get_from(router: &axum::Router, uri: &str) -> (StatusCode, axum::http::HeaderMap, String) {
        let request = axum::http::Request::builder()
            .uri(uri)
            .body(axum::body::Body::empty())
            .expect("hand-crafted test request is well-formed");
        let response = tower::ServiceExt::oneshot(router.clone(), request)
            .await
            .expect("oneshot against an in-process router never fails");
        let (parts, body) = response.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX)
            .await
            .expect("response body is small and finite in tests");
        (parts.status, parts.headers, String::from_utf8_lossy(&body).into_owned())
    }

    /// The route template the answer to `uri` reports, if it reports one.
    async fn matched_route(router: &axum::Router, uri: &str) -> Option<String> {
        let request = axum::http::Request::builder()
            .uri(uri)
            .body(axum::body::Body::empty())
            .expect("hand-crafted test request is well-formed");
        let response = tower::ServiceExt::oneshot(router.clone(), request)
            .await
            .expect("oneshot against an in-process router never fails");
        response
            .extensions()
            .get::<crate::MatchedRoute>()
            .map(|route| route.as_str().to_owned())
    }

    #[tokio::test]
    async fn an_activated_project_serves_its_pages_through_a_router_taken_before() {
        let root = projects(&[("things", "0001")]);
        let cpe = Cpe::new(&config_for(root.path()));
        let before = cpe.router();
        for uri in [
            "/",
            "/things/",
            "/things/things/lamp",
            "/_static/cpe/tokens.css",
            "/nope",
        ] {
            let (status, headers, _) = get_from(&before, uri).await;
            assert_unavailable(status, &headers, uri);
        }
        assert!(cpe.projects().is_empty());

        // On a clone, as a host that moves one into `spawn_blocking` does.
        cpe.clone().activate(
            &FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
            &configs(&[("0001", THINGS)]),
        );

        let (status, _, body) = get_from(&before, "/things/").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("Things Fixture"), "{body}");
        let (status, _, body) = get_from(&before, "/things/things/lamp").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("Brass lamp"), "{body}");
        let (status, _, _) = get_from(&before, "/things/things/no-such-thing").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _, _) = get_from(&before, "/_static/cpe/tokens.css").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            matched_route(&before, "/things/things/lamp").await.as_deref(),
            Some("/things/things/{id}")
        );
        assert_eq!(
            matched_route(&before, "/things/things/no-such-thing").await.as_deref(),
            Some("/things/things/{id}")
        );
        assert_eq!(matched_route(&before, "/").await.as_deref(), Some("/"));
        assert_eq!(matched_route(&before, "/things/no-such-page").await, None);
        assert_eq!(matched_route(&before, "/no-such-project/").await, None);
        assert_eq!(
            cpe.projects(),
            vec![ProjectSummary {
                id: "things".to_owned(),
                title: "Things Fixture".to_owned(),
                url: "/things/".to_owned(),
            }]
        );
    }

    /// A projection that panics, as a hook or an adapter with a bug would.
    struct PanickingProjection;

    impl ArchiveProjection for PanickingProjection {
        fn snapshot(&self, shortcode: &str) -> Result<ProjectSnapshot, ProjectionError> {
            if shortcode == "0001" {
                Ok(snapshot("0001", "Brass lamp"))
            } else {
                panic!("the projection panics for {shortcode}")
            }
        }
    }

    /// A fake that also serves `self.1` for shortcode `0004`, whatever shortcode that snapshot
    /// has: the fake alone keys a snapshot by its own.
    struct Mismatching(FakeArchiveProjection, ProjectSnapshot);

    impl ArchiveProjection for Mismatching {
        fn snapshot(&self, shortcode: &str) -> Result<ProjectSnapshot, ProjectionError> {
            if shortcode == "0004" {
                Ok(self.1.clone())
            } else {
                self.0.snapshot(shortcode)
            }
        }

        fn location_present(&self, shortcode: &str) -> bool {
            self.0.location_present(shortcode)
        }
    }

    /// The projection of the cases below: `0001` and `0005` to `0018` are served, `0003` is
    /// unavailable, `0004` serves a snapshot of `0001`, and `0002` it does not know.
    fn failing_projection() -> Mismatching {
        let mismatched = ProjectSnapshot {
            shortcode: "0001".to_owned(),
            ..snapshot("0004", "Brass lamp")
        };
        let served = (5..=18).fold(
            FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
            |projection, number| projection.with_project(snapshot(&format!("{number:04}"), "Brass lamp")),
        );
        Mismatching(served.with_unavailable("0003"), mismatched)
    }

    /// Each project that fails, as `(folder, SHORTCODE)`, the deposited files that make it fail,
    /// and the cause its report names.
    fn failing_projects() -> (Vec<(&'static str, &'static str, &'static str)>, FakeDepositedFiles) {
        let delta = std::fs::read_to_string(fixture().join("delta/config.kdl")).expect("the fixture is readable");
        let reads_curation = things_of("0016").replace(
            "        id from=\"iri\"\n",
            "        id from=\"iri\"\n        curated \"note\" key=\"note\" type=\"text\"\n",
        );
        assert_ne!(reads_curation, things_of("0016"), "the fixture's class has an id node");
        let files = configs(&[
            ("0001", THINGS),
            ("0003", &things_of("0003")),
            ("0004", &things_of("0004")),
            ("0005", &delta),
            ("0006", "this is { not a project\n"),
            ("0012", &things_with_narrative("0012")),
            ("0014", &things_with_narrative("0014")),
            ("0015", &things_with_narrative("0015")),
            ("0016", &reads_curation),
            ("0017", THINGS),
            ("0018", &things_of("0018")),
        ])
        .with_file("0010", "curation.csv", "iri\n")
        .with_unavailable_file("0012", "narrative/home.en.md")
        .with_unavailable_file("0018", "curation.csv")
        .with_file("0013", "config.kdl", [0xff, 0xfe])
        .with_file("0014", "narrative/home.md", [0xff, 0xfe]);
        let cases = vec![
            ("outage", "0003", "is unavailable: simulated outage"),
            ("mismatch", "0004", "requested project 0004, but the snapshot is of 0001"),
            ("no-remodel", "0005", "has no 'remodel' block"),
            ("broken", "0006", "failed to parse config.kdl"),
            ("no-config", "0010", "0010/config.kdl: project 0010 deposited no config.kdl"),
            (
                "no-media-project",
                "0011",
                "0011/config.kdl: no deposited files for project \"0011\"",
            ),
            (
                "narrative-outage",
                "0012",
                "0012/narrative/home.en.md: the deposited files are unavailable",
            ),
            ("latin1-config", "0013", "0013/config.kdl is not valid UTF-8"),
            ("latin1-narrative", "0014", "0014/narrative/home.md is not valid UTF-8"),
            (
                "missing-narrative",
                "0015",
                "narrative file 'home.md' not found among the project's narrative files",
            ),
            (
                "no-curation",
                "0016",
                "0016/curation.csv: project 0016 deposited no curation file, and its remodel block reads curated \
                 values",
            ),
            (
                "other-shortcode",
                "0017",
                "0017/config.kdl declares shortcode 0001, but the folder's SHORTCODE is 0017",
            ),
            (
                "curation-outage",
                "0018",
                "0018/curation.csv: the deposited files are unavailable",
            ),
        ];
        (cases, files)
    }

    /// Each cause of a project that fails is reported as that cause, so that the
    /// 503s of the test below are not many times one unrelated failure.
    #[test]
    fn a_project_that_cannot_be_loaded_is_reported_with_its_cause() {
        let projection = failing_projection();
        let (cases, files) = failing_projects();
        let (_root, things) = discovered("0001");
        let sources = |discovered: &DiscoveredProject| super::port_sources(&projection, &files, &[], discovered);
        assert!(super::load(&things, &sources).is_ok(), "the fixture loads");

        for (_, shortcode, cause) in cases {
            let (_root, project) = discovered(shortcode);
            let error = super::load(&project, &sources).expect_err("the project does not load");
            let super::NotLoaded::Failed(report) = &error else {
                panic!("{shortcode} is failed, not unknown: {error:?}");
            };
            assert!(report.contains(cause), "{shortcode}: {cause:?} is not in {error:?}");
        }
        let (_root, unknown) = discovered("0002");
        let error = super::load(&unknown, &sources).expect_err("the project does not load");
        assert!(
            matches!(&error, super::NotLoaded::Unknown(report) if report.contains("holds no project 0002")),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn a_project_that_does_not_activate_fails_alone() {
        let (cases, files) = failing_projects();
        let mut folders = vec![("things", "0001")];
        folders.extend(cases.iter().map(|(id, shortcode, _)| (*id, *shortcode)));
        let root = projects(&folders);
        let cpe = Cpe::new(&config_for(root.path()));

        cpe.activate(&failing_projection(), &files);

        let (status, _, body) = get(&cpe, "/things/things/lamp").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        for (id, _, _) in &cases {
            for uri in [format!("/{id}"), format!("/{id}/"), format!("/{id}/things/lamp")] {
                let (status, headers, _) = get(&cpe, &uri).await;
                assert_unavailable(status, &headers, &uri);
            }
        }
        for uri in ["/nope", "/nope/things/lamp", "/UNKNOWN/"] {
            let (status, headers, body) = get(&cpe, uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert!(!headers.contains_key(header::RETRY_AFTER), "{uri}");
            assert!(body.contains("This address does not name a project."), "{uri}: {body}");
        }
        assert_eq!(cpe.projects().len(), 1);
        let (status, _, overview) = get(&cpe, "/").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            overview.matches("class=\"teaser\"").count(),
            1,
            "the overview lists the one served project: {overview}"
        );
        assert!(overview.contains("href=\"/things/\""), "{overview}");
    }

    /// `uri`'s answer with the headers that vary between two requests taken out.
    async fn answer(cpe: &Cpe, uri: &str) -> (StatusCode, axum::http::HeaderMap, String) {
        let (status, mut headers, body) = get(cpe, uri).await;
        headers.remove(header::DATE);
        (status, headers, body)
    }

    /// Asserts that each path under `prefix` is answered as the same path under a prefix that
    /// names no project folder: CPE's 404, with nothing that tells the two apart.
    async fn assert_answered_as_no_project(cpe: &Cpe, prefix: &str) {
        for path in ["", "/", "/things/lamp"] {
            let (uri, nowhere) = (format!("/{prefix}{path}"), format!("/no-such-folder{path}"));
            let answered = answer(cpe, &uri).await;
            assert_eq!(answered.0, StatusCode::NOT_FOUND, "{uri}");
            assert!(!answered.1.contains_key(header::RETRY_AFTER), "{uri}");
            assert_eq!(answered.1[header::CACHE_CONTROL], "no-store", "{uri}");
            assert!(
                answered.2.contains("This address does not name a project."),
                "{uri}: {}",
                answered.2
            );
            assert_eq!(answered, answer(cpe, &nowhere).await, "{uri} and {nowhere}");
        }
    }

    /// CPE over `things` (0001, served), `unknown` (0002, no Ready token) and `outage` (0003,
    /// failed), with `hidden` the shortcodes of the Hidden projects.
    fn served_unknown_and_failed(hidden: &[&str]) -> (tempfile::TempDir, Cpe) {
        let root = projects(&[("things", "0001"), ("unknown", "0002"), ("outage", "0003")]);
        let cpe = Cpe::new(&crate::CpeConfig {
            hidden_shortcodes: hidden.iter().map(|&shortcode| shortcode.to_owned()).collect(),
            ..config_for(root.path())
        });
        cpe.activate(
            &FakeArchiveProjection::default()
                .with_project(snapshot("0001", "Brass lamp"))
                .with_unavailable("0003"),
            &configs(&[
                ("0001", THINGS),
                ("0002", &things_of("0002")),
                ("0003", &things_of("0003")),
            ]),
        );
        (root, cpe)
    }

    /// Catches an unknown project answered 503, which tells a visitor that it exists.
    #[tokio::test]
    async fn a_project_with_no_ready_token_answers_as_a_path_that_names_no_project() {
        let (_root, cpe) = served_unknown_and_failed(&[]);

        assert_answered_as_no_project(&cpe, "unknown").await;
        assert_eq!(cpe.projects().len(), 1);
        let (_, _, overview) = get(&cpe, "/").await;
        assert!(!overview.contains("/unknown/"), "{overview}");
    }

    /// Catches hidden ids collected from every folder: the header alone would tell a hidden
    /// unknown project's 404 apart.
    #[tokio::test]
    async fn a_hidden_project_with_no_ready_token_answers_that_404_without_x_robots_tag() {
        let (_root, cpe) = served_unknown_and_failed(&["0001", "0002", "0003"]);

        assert_answered_as_no_project(&cpe, "unknown").await;
        for uri in ["/unknown", "/unknown/", "/unknown/things/lamp"] {
            let (_, headers, _) = get(&cpe, uri).await;
            assert!(!headers.contains_key("x-robots-tag"), "{uri}");
        }
    }

    /// CPE serving `things` (0001), whose home page holds a list without an id.
    fn served_with_an_unnamed_list() -> (tempfile::TempDir, Cpe) {
        let root = projects(&[("things", "0001")]);
        let cpe = Cpe::new(&config_for(root.path()));
        cpe.activate(
            &FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
            &configs(&[("0001", &things_with_home("0001", "    resource-list class=\"Thing\""))]),
        );
        (root, cpe)
    }

    /// Catches a 404 a cache may keep: a served project's path may name a page after the next
    /// re-activation. One per kind of 404 site, so that a layer dropped, or moved inside one
    /// route's router, fails here.
    #[tokio::test]
    async fn a_served_projects_404_is_not_stored_either() {
        let (_root, cpe) = served_with_an_unnamed_list();

        for uri in [
            "/things/no-such-page",
            "/things/things/no-such-thing",
            "/things/_sort",
            "/things/_assets/assets/no-such-file.webp",
            "/_static/cpe/no-such-file.css",
            "/things/_static/cpe/no-such-file.css",
            "/_static/image-viewer/no-such-file.js",
        ] {
            let (status, headers, body) = get(&cpe, uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
            assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{uri}");
        }
    }

    /// Catches a layer that touches more than a 404: a served file keeps its own caching.
    #[tokio::test]
    async fn a_served_projects_files_keep_their_own_cache_headers() {
        let (_root, cpe) = served_with_an_unnamed_list();

        let (status, headers, _) = get(&cpe, "/_static/cpe/cpe.js").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
        assert!(headers.contains_key(header::ETAG));
        for uri in ["/_static/cpe/shell.css", "/things/_static/cpe/shell.css"] {
            let (status, headers, _) = get(&cpe, uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert!(!headers.contains_key(header::CACHE_CONTROL), "{uri}");
            assert!(!headers.contains_key(header::ETAG), "{uri}");
        }
    }

    /// Catches a failed project answered with the plain pre-activation page, and an offline page
    /// that reflects the project or the request.
    #[tokio::test]
    async fn a_failed_project_answers_503_with_the_offline_page_in_bare_chrome() {
        let (_root, cpe) = served_unknown_and_failed(&[]);

        for uri in ["/outage/", "/outage/any/path?x=1"] {
            let (status, headers, body) = get(&cpe, uri).await;
            assert_unavailable(status, &headers, uri);
            assert!(body.contains(">This project is temporarily unavailable</h1>"), "{uri}: {body}");
            assert!(body.contains(r#"href="/_static/cpe/shell.css""#), "{uri}: {body}");
            for echoed in ["outage", "any/path", "x=1"] {
                assert!(!body.contains(echoed), "{uri}: the page holds {echoed:?}: {body}");
            }
        }
    }

    /// Catches the language read after the 503 branch: the offline page would stay English.
    #[tokio::test]
    async fn a_failed_projects_offline_page_follows_the_requested_language() {
        let (_root, cpe) = served_unknown_and_failed(&[]);

        let (status, headers, body) = get(&cpe, "/outage/?lang=de").await;
        assert_unavailable(status, &headers, "/outage/?lang=de");
        assert!(body.contains(r#"<html lang="de""#), "{body}");
        assert!(body.contains("Dieses Projekt ist vorübergehend nicht verfügbar"), "{body}");
    }

    /// An activation with only `statuses`.
    fn with_statuses(statuses: &[(&str, super::ProjectStatus)]) -> super::Activated {
        super::Activated {
            router: axum::Router::new(),
            projects: Vec::new(),
            statuses: statuses.iter().map(|(id, status)| ((*id).to_owned(), status.clone())).collect(),
        }
    }

    #[test]
    fn withdrawn_by_names_the_served_projects_sync_no_longer_knows_and_no_other() {
        use super::ProjectStatus;
        let (loaded, unknown, failed) = (
            ProjectStatus::Loaded { warnings: Vec::new() },
            ProjectStatus::Unknown { report: String::new() },
            ProjectStatus::Failed { report: String::new() },
        );
        let current = with_statuses(&[
            ("served-then-unknown", loaded.clone()),
            ("served-then-served", loaded.clone()),
            ("unknown-then-unknown", unknown.clone()),
            ("failed-then-unknown", failed.clone()),
            ("served-then-failed", loaded.clone()),
        ]);
        let next = with_statuses(&[
            ("served-then-unknown", unknown.clone()),
            ("served-then-served", loaded),
            ("unknown-then-unknown", unknown.clone()),
            ("failed-then-unknown", unknown.clone()),
            ("served-then-failed", failed),
            ("new-and-unknown", unknown),
        ]);

        assert_eq!(super::withdrawn_by(&current, &next), vec!["served-then-unknown".to_owned()]);
    }

    #[tokio::test]
    async fn a_hidden_project_that_is_served_or_failed_carries_x_robots_tag_on_every_answer() {
        let (_root, cpe) = served_unknown_and_failed(&["0001", "0002", "0003"]);

        for uri in [
            "/things/",
            "/things/things/lamp",
            "/things/no-such-page",
            "/outage",
            "/outage/x",
        ] {
            let (_, headers, _) = get(&cpe, uri).await;
            assert_eq!(headers["x-robots-tag"], "noindex, nofollow", "{uri}");
        }
        let (status, headers, _) = get(&cpe, "/outage/").await;
        assert_unavailable(status, &headers, "/outage/");
    }

    #[tokio::test]
    async fn folders_that_share_a_shortcode_both_answer_503_and_nothing_is_fetched() {
        let root = projects(&[("first", "0001"), ("second", "0001")]);
        let cpe = Cpe::new(&config_for(root.path()));
        let files = configs(&[("0001", THINGS)]);

        cpe.activate(
            &FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
            &files,
        );

        for uri in ["/first/", "/second/", "/first/things/lamp"] {
            let (status, headers, _) = get(&cpe, uri).await;
            assert_unavailable(status, &headers, uri);
        }
        assert!(cpe.projects().is_empty());
        assert_eq!(files.requests(), [] as [(String, String); 0]);
    }

    /// Catches hidden ids collected from the served projects only.
    #[tokio::test]
    async fn folders_that_share_a_hidden_shortcode_both_answer_503_with_x_robots_tag() {
        let root = projects(&[("first", "00AB"), ("second", "00AB")]);
        let cpe = Cpe::new(&crate::CpeConfig {
            // Lower case: a host that hands the set over unnormalised still hides the project.
            hidden_shortcodes: std::collections::BTreeSet::from(["00ab".to_owned()]),
            ..config_for(root.path())
        });

        cpe.activate(
            &FakeArchiveProjection::default().with_project(snapshot("00AB", "Brass lamp")),
            &configs(&[("00AB", THINGS)]),
        );

        for uri in ["/first/", "/second/", "/first/things/lamp"] {
            let (status, headers, _) = get(&cpe, uri).await;
            assert_unavailable(status, &headers, uri);
            assert_eq!(headers["x-robots-tag"], "noindex, nofollow", "{uri}");
        }
    }

    /// The names are the base files the config names and their variants, in the site's
    /// languages (`en`, `de`); a name holding a path separator is never asked for.
    #[test]
    fn activation_asks_the_files_port_for_the_config_the_named_narrative_and_the_curation_only() {
        let config = things_with_home(
            "0001",
            "    narrative file=\"home.md\"\n    narrative file=\"../up.md\"\n    narrative file=\"a\\\\b.md\"",
        )
        .replace(
            "        show-properties \"name\"\n",
            "        show-properties \"name\"\n        narrative-for \"lamp\" file=\"lamp.md\"\n        \
             narrative-for \"x\" file=\"sub/x.md\"\n",
        );
        assert!(config.contains("narrative-for \"lamp\""), "the fixture has a resource-detail");
        let files = configs(&[("0001", &config)]).with_file("0001", "narrative/home.en.md", "# Home\n");
        let (_root, project) = discovered("0001");
        let projection = FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp"));

        let _ = super::port_sources(&projection, &files, &[], &project).expect("the store builds");

        let names: Vec<String> = files.requests().into_iter().map(|(_, name)| name).collect();
        assert_eq!(
            names,
            [
                "config.kdl",
                "narrative/home.md",
                "narrative/home.en.md",
                "narrative/home.de.md",
                "narrative/lamp.md",
                "narrative/lamp.en.md",
                "narrative/lamp.de.md",
                "curation.csv",
            ]
        );
        assert!(files.requests().iter().all(|(shortcode, _)| shortcode == "0001"));
    }

    #[tokio::test]
    async fn a_missing_variant_of_a_narrative_falls_back_to_the_default_language() {
        let root = projects(&[("things", "0001")]);
        let cpe = Cpe::new(&config_for(root.path()));
        let files = configs(&[("0001", &things_with_narrative("0001"))]).with_file(
            "0001",
            "narrative/home.en.md",
            "# Lamps\n\nThe English narrative.\n",
        );

        cpe.activate(
            &FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
            &files,
        );

        for uri in ["/things/?lang=en", "/things/?lang=de"] {
            let (status, _, body) = get(&cpe, uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}: {body}");
            assert!(body.contains("The English narrative."), "{uri}: {body}");
        }
    }

    #[tokio::test]
    async fn a_project_without_a_curation_file_whose_mapping_reads_none_is_served() {
        let root = projects(&[("things", "0001")]);
        let cpe = Cpe::new(&config_for(root.path()));
        let files = configs(&[("0001", THINGS)]);

        cpe.activate(
            &FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
            &files,
        );

        assert!(files.requests().contains(&("0001".to_owned(), "curation.csv".to_owned())));
        let (status, _, body) = get(&cpe, "/things/things/lamp").await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    #[tokio::test]
    async fn a_panic_while_one_project_activates_stops_neither_activate_nor_the_others() {
        let root = projects(&[("panics", "0009"), ("things", "0001")]);
        let cpe = Cpe::new(&config_for(root.path()));

        cpe.activate(
            &PanickingProjection,
            &configs(&[("0001", THINGS), ("0009", &things_of("0009"))]),
        );

        let (status, _, body) = get(&cpe, "/things/things/lamp").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, headers, _) = get(&cpe, "/panics/").await;
        assert_unavailable(status, &headers, "/panics/");
    }

    #[tokio::test]
    async fn with_no_projects_folder_the_overview_is_empty_and_every_other_path_is_cpes_not_found_once_activated() {
        let cpe = Cpe::new(&config_for(&fixture().join("no-such-folder")));
        let (status, headers, _) = get(&cpe, "/things/").await;
        assert_unavailable(status, &headers, "before activate");

        cpe.activate(
            &FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
            &configs(&[("0001", THINGS)]),
        );

        assert!(cpe.projects().is_empty());
        let (status, headers, body) = get(&cpe, "/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(!headers.contains_key(header::RETRY_AFTER));
        assert!(body.contains("No projects are being presented yet."), "{body}");
        for uri in ["/things/", "/incunabula/books"] {
            let (status, headers, body) = get(&cpe, uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert!(!headers.contains_key(header::RETRY_AFTER), "{uri}");
            assert!(body.contains("This address does not name a project."), "{uri}: {body}");
        }
    }

    #[tokio::test]
    async fn a_refused_configuration_is_not_activated() {
        let root = projects(&[("things", "0001")]);
        let config = crate::CpeConfig {
            public_origin: Some("https://repository.dasch.swiss/cpe".to_owned()),
            ..config_for(root.path())
        };
        let cpe = Cpe::new(&config);
        cpe.activate(
            &FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
            &configs(&[("0001", THINGS)]),
        );
        for uri in ["/", "/things/", "/_static/cpe/tokens.css"] {
            let (status, headers, _) = get(&cpe, uri).await;
            assert_unavailable(status, &headers, uri);
        }
    }

    /// The store is a read model: it is rebuilt from empty from what the ports serve, holds
    /// nothing else, and follows each of them (ADR-0008, ADR-0012).
    #[tokio::test]
    async fn the_store_is_rebuilt_from_the_ports_alone_and_follows_each() {
        let root = projects(&[("things", "0001")]);
        let uris = ["/things/", "/things/things/lamp"];
        let pages_of = |name: &'static str, config: String, narrative: &'static str| {
            let config_for = config_for(root.path());
            async move {
                let cpe = Cpe::new(&config_for);
                let files = configs(&[("0001", &config)]).with_file("0001", "narrative/home.en.md", narrative);
                cpe.activate(&FakeArchiveProjection::default().with_project(snapshot("0001", name)), &files);
                let mut pages = Vec::new();
                for uri in uris {
                    let (status, _, body) = get(&cpe, uri).await;
                    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
                    pages.push(body);
                }
                pages
            }
        };
        let config = || things_with_narrative("0001");

        let first = pages_of("Brass lamp", config(), "# Lamps\n\nOf brass.\n").await;
        let second = pages_of("Brass lamp", config(), "# Lamps\n\nOf brass.\n").await;
        assert_eq!(first, second, "two builds from the same ports serve the same pages");
        assert!(first[1].contains("Brass lamp"), "{}", first[1]);
        assert!(first[0].contains("Of brass."), "{}", first[0]);

        let changed = pages_of("Copper kettle", config(), "# Lamps\n\nOf brass.\n").await;
        assert!(changed[1].contains("Copper kettle"), "{}", changed[1]);
        assert!(!changed[1].contains("Brass lamp"), "{}", changed[1]);

        let retitled = config().replace("title \"Things Fixture\"", "title \"Lamps Fixture\"");
        let changed = pages_of("Brass lamp", retitled, "# Lamps\n\nOf brass.\n").await;
        assert!(
            changed[0].contains("Lamps Fixture") && !changed[0].contains("Things Fixture"),
            "{}",
            changed[0]
        );

        let changed = pages_of("Brass lamp", config(), "# Lamps\n\nOf copper.\n").await;
        assert!(
            changed[0].contains("Of copper.") && !changed[0].contains("Of brass."),
            "{}",
            changed[0]
        );
    }

    #[tokio::test]
    async fn a_second_activation_replaces_what_is_served() {
        let root = projects(&[("things", "0001")]);
        let cpe = Cpe::new(&config_for(root.path()));
        let files = configs(&[("0001", THINGS)]);
        cpe.activate(
            &FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
            &files,
        );
        cpe.activate(
            &FakeArchiveProjection::default().with_project(snapshot("0001", "Copper kettle")),
            &files,
        );
        let (status, _, body) = get(&cpe, "/things/things/lamp").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Copper kettle") && !body.contains("Brass lamp"), "{body}");
    }

    /// The text [`summarise`] gives every Thing as its `summary`.
    pub(crate) const SUMMARY: &str = "Summarised by the host's hook";

    /// A host's hook: every Thing's `summary` is [`SUMMARY`].
    fn summarise(draft: &mut Draft<'_>, _: &mut Refusals) {
        let things: Vec<&str> = draft.entries_of("Thing").iter().map(|thing| thing.iri()).collect();
        for iri in things {
            draft.provide_text(iri, "summary", SUMMARY, None);
        }
    }

    /// A host's row for the folder `project`, with [`summarise`].
    pub(crate) fn host_hook(project: &'static str) -> Hook {
        Hook { project, remodel: summarise }
    }

    /// The fixture config whose `remodel` block declares a hook that provides `summary` on a
    /// Thing, which the Thing's page shows.
    pub(crate) fn things_with_hook() -> String {
        let config = THINGS
            .replace(
                "    shortcode \"0001\"\n",
                "    shortcode \"0001\"\n    hook {\n        provides \"summary\" class=\"Thing\"\n    }\n",
            )
            .replace("show-properties \"name\"\n", "show-properties \"name\" \"summary\"\n");
        assert!(
            config.contains("provides \"summary\"") && config.contains("show-properties \"name\" \"summary\""),
            "the fixture has a remodel block and a resource-detail"
        );
        config
    }

    #[tokio::test]
    async fn a_project_whose_block_declares_a_hook_is_served_with_the_hosts_row() {
        let root = projects(&[("things", "0001")]);
        let cpe = Cpe::new(&config_for(root.path()));

        cpe.activate_with_hooks(
            &FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp")),
            &configs(&[("0001", &things_with_hook())]),
            &[host_hook("things")],
        );

        let (status, _, body) = get(&cpe, "/things/things/lamp").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("Brass lamp") && body.contains(SUMMARY), "{body}");
    }

    #[tokio::test]
    async fn a_project_whose_block_declares_a_hook_answers_503_without_a_row() {
        let root = projects(&[("things", "0001")]);
        let cpe = Cpe::new(&config_for(root.path()));
        let projection = FakeArchiveProjection::default().with_project(snapshot("0001", "Brass lamp"));
        let files = configs(&[("0001", &things_with_hook())]);
        let (_root, things) = discovered("0001");

        let Err(super::NotLoaded::Failed(report)) =
            super::port_sources(&projection, &files, &[host_hook("other")], &things)
        else {
            panic!("the block's hook is not registered, so the project fails");
        };
        assert!(report.contains("hook-not-registered"), "{report}");

        cpe.activate_with_hooks(&projection, &files, &[host_hook("other")]);
        let (status, headers, _) = get(&cpe, "/things/").await;
        assert_unavailable(status, &headers, "/things/");
    }

    /// A folder with two rows: one in `cpe-store-build`'s table (`incunabula`) and one of the
    /// host's, or two of the host's. Each refuses that project alone, with a report, and never
    /// panics.
    #[tokio::test]
    async fn a_hook_registered_twice_refuses_its_project_alone() {
        let projection = FakeArchiveProjection::default()
            .with_project(snapshot("0001", "Brass lamp"))
            .with_project(snapshot("0002", "Copper kettle"));
        let files = configs(&[("0001", &things_with_hook()), ("0002", &things_of("0002"))]);
        let cases: [(&str, Vec<Hook>, &str); 2] = [
            (
                "incunabula",
                vec![host_hook("incunabula")],
                "1 row(s) in cpe-store-build's table and 1 among the host's hooks name the folder incunabula",
            ),
            (
                "things",
                vec![host_hook("things"), host_hook("things")],
                "0 row(s) in cpe-store-build's table and 2 among the host's hooks name the folder things",
            ),
        ];

        for (folder, hooks, cause) in cases {
            let root = projects(&[(folder, "0001"), ("kettle", "0002")]);
            let project = crate::discovery::discover_for_activation(root.path())
                .projects
                .into_iter()
                .find(|project| project.id == folder)
                .expect("the folder is a project");
            let Err(super::NotLoaded::Failed(report)) = super::port_sources(&projection, &files, &hooks, &project)
            else {
                panic!("{folder}: a hook registered twice fails the project");
            };
            assert!(
                report.contains("its hook is registered twice") && report.contains(cause),
                "{folder}: {report}"
            );

            let cpe = Cpe::new(&config_for(root.path()));
            cpe.activate_with_hooks(&projection, &files, &hooks);
            let uri = format!("/{folder}/");
            let (status, headers, _) = get(&cpe, &uri).await;
            assert_unavailable(status, &headers, &uri);
            let (status, _, body) = get(&cpe, "/kettle/things/lamp").await;
            assert_eq!(status, StatusCode::OK, "{folder}: {body}");
            assert!(body.contains("Copper kettle"), "{folder}: {body}");
        }
    }

    /// The committed project folders, `sync`'s committed data and `media`'s.
    fn committed_projects() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../projects")
    }

    fn sync_data() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sync/data")
    }

    fn media_data() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../media/data")
    }

    /// Incunabula as the area binary serves it: its committed folder, its store built from
    /// `sync`'s adapter over the committed 0803 data, and its config, narrative and curation read
    /// through `media`'s adapter over the committed deposited files.
    #[tokio::test]
    async fn incunabula_activates_from_the_committed_data_and_serves_its_pages() {
        let cpe = Cpe::new(&config_for(&committed_projects()));
        cpe.activate(&LiveArchiveProjection::new(sync_data()), &LiveDepositedFiles::new(media_data()));

        assert_eq!(
            cpe.projects().iter().map(|project| project.id.as_str()).collect::<Vec<_>>(),
            ["incunabula"]
        );
        for (uri, marker) in INCUNABULA_PAGES {
            let (status, _, body) = get(&cpe, uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert!(body.contains(marker), "{uri} does not show {marker:?}");
        }
    }

    /// The start page, a book's page and a border strip's record page, each with its heading. The
    /// last two headings are values of the committed data.
    const INCUNABULA_PAGES: [(&str, &str); 3] = [
        ("/incunabula/", "<h1>Die Bilderfolgen der Basler Frühdrucke"),
        (
            "/incunabula/books/bereitung",
            "<h1 class=\"record__title\">Bereitung zu dem Heiligen Sakrament",
        ),
        ("/incunabula/strips/l-10", "<h1 class=\"record__title\">l_10"),
    ];

    /// The length and the SHA-256 of Incunabula's whole store text, header included. The header
    /// names the two ports the text came through, so it differs from the prototype's `data.sql`;
    /// the text below it is the prototype's, which the body pin below holds.
    ///
    /// The text follows the committed 0803 data, Incunabula's `remodel` block and the builder.
    /// When one of them changes it on purpose, put the two values the failure prints here.
    const INCUNABULA_STORE_BYTES: usize = 5_631_888;
    const INCUNABULA_STORE_SHA256: &str = "36da32247854b09743fd7177fc91c70be2821dd143efa6bf73f49e9c601d0c86";

    /// Incunabula's store text as the area binary builds it from the committed data.
    fn incunabula_store_text() -> String {
        let discovered = crate::discovery::discover_for_activation(&committed_projects())
            .projects
            .into_iter()
            .find(|project| project.id == "incunabula")
            .expect("Incunabula's folder is committed");
        let projection = LiveArchiveProjection::new(sync_data());
        let files = LiveDepositedFiles::new(media_data());
        super::port_sources(&projection, &files, &[], &discovered)
            .expect("Incunabula's store builds from the committed 0803 data")
            .store_sql
    }

    fn sha256(text: &str) -> String {
        format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(text.as_bytes()))
    }

    #[test]
    fn incunabulas_whole_store_text_is_pinned() {
        let sql = incunabula_store_text();
        assert_eq!(
            (sql.len(), sha256(&sql).as_str()),
            (INCUNABULA_STORE_BYTES, INCUNABULA_STORE_SHA256)
        );
    }

    /// The length and the SHA-256 of Incunabula's store text below its header, which ends at the
    /// first blank line. They are those of `dsp-incubator cpe/projects/incunabula/data.sql` at
    /// `d68f214b` below its header, and they change only when the committed 0803 data,
    /// Incunabula's `remodel` block or the builder's tables do: a change to the header alone
    /// leaves them as they are.
    const INCUNABULA_STORE_BODY_BYTES: usize = 5_631_489;
    const INCUNABULA_STORE_BODY_SHA256: &str = "dfd33273fd48b23b64986a2be880d02bdd9a91c7f65c8b1b8b3ef5e27a0f25af";

    #[test]
    fn incunabulas_store_text_below_its_header_is_the_prototypes() {
        let sql = incunabula_store_text();
        let (header, body) = sql.split_once("\n\n").expect("the header ends at a blank line");
        assert!(
            header.lines().all(|line| line.starts_with("-- ")),
            "every header line is a comment: {header}"
        );
        assert_eq!(
            (body.len(), sha256(body).as_str()),
            (INCUNABULA_STORE_BODY_BYTES, INCUNABULA_STORE_BODY_SHA256)
        );
    }

    /// A missing or empty location is a broken deployment, never a project with no Ready token.
    #[tokio::test]
    async fn without_the_data_directory_or_with_an_empty_one_incunabula_answers_503_on_its_prefix() {
        let empty = tempfile::tempdir().expect("a temporary directory");
        for location in [sync_data().join("no-such-folder"), empty.path().to_owned()] {
            let cpe = Cpe::new(&config_for(&committed_projects()));
            cpe.activate(&LiveArchiveProjection::new(location), &LiveDepositedFiles::new(media_data()));
            assert_incunabula_answers_503(&cpe).await;
        }
    }

    /// A broken token, and one that names a generation the location does not hold, are a broken
    /// project, never a project with no Ready token.
    #[tokio::test]
    async fn with_a_broken_ready_token_or_one_naming_a_missing_generation_incunabula_answers_503() {
        let token = std::fs::read(sync_data().join("0803/.ready")).expect("Incunabula's token is committed");
        for token in [token, b"{}\n".to_vec()] {
            let location = tempfile::tempdir().expect("a temporary directory");
            std::fs::create_dir(location.path().join("0803")).expect("the project directory is created");
            std::fs::write(location.path().join("0803/.ready"), token).expect("the token is written");
            let cpe = Cpe::new(&config_for(&committed_projects()));
            cpe.activate(
                &LiveArchiveProjection::new(location.path()),
                &LiveDepositedFiles::new(media_data()),
            );
            assert_incunabula_answers_503(&cpe).await;
        }
    }

    #[tokio::test]
    async fn without_the_media_directory_incunabula_answers_503_on_its_prefix() {
        let cpe = Cpe::new(&config_for(&committed_projects()));
        cpe.activate(
            &LiveArchiveProjection::new(sync_data()),
            &LiveDepositedFiles::new(media_data().join("no-such-folder")),
        );
        assert_incunabula_answers_503(&cpe).await;
    }

    /// Incunabula answers 503, and the overview does not list it.
    async fn assert_incunabula_answers_503(cpe: &Cpe) {
        assert!(cpe.projects().is_empty());
        for uri in ["/incunabula/", "/incunabula/books"] {
            let (status, headers, _) = get(cpe, uri).await;
            assert_unavailable(status, &headers, uri);
        }
        let (status, _, overview) = get(cpe, "/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            !overview.contains("class=\"teaser\"") && !overview.contains("incunabula/"),
            "a project that answers 503 is not linked: {overview}"
        );
        let (status, _, _) = get(cpe, "/nope").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
