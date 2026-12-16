//! The status of the search index: missing, current, or out of date with
//! the named causes, computed on demand against the current inputs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use rusqlite::{params, Connection, OptionalExtension};

use super::build::StoredDiagnostic;
use super::fingerprint::{inputs, overall, Inputs, Part};
use crate::ir::error::IrError;
use crate::ir::search_query::{DimensionProblem, ScopedFilterWithoutValue};
use crate::ir::view_config;

/// How many file paths a [`Cause::Files`] or [`Cause::NotLoaded`] names.
pub const FILES_NAMED: usize = 5;

/// What the stored index records about its build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltIndex {
    pub built_at: String,
    pub segment_count: u64,
    pub row_count: u64,
    pub term_count: u64,
    pub cap_count: u64,
    /// The stored diagnostics, in the order the build wrote them.
    pub diagnostics: Vec<StoredDiagnostic>,
}

/// The search index against the current inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexStatus {
    /// No index is built.
    Missing,
    /// The index was built from the current inputs.
    Current(BuiltIndex),
    /// The inputs differ from those the index was built from; `causes` is
    /// never empty.
    OutOfDate { index: BuiltIndex, causes: Vec<Cause> },
}

/// Why the index is out of date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    Engine,
    Profile,
    Realisations,
    /// Views were added or removed, or a view's search inclusion changed.
    Views,
    /// A searched view's settings, bound files, chunks or windows' cells;
    /// `name` is the view's current name, `None` when the view is gone.
    View {
        id: i64,
        name: Option<String>,
    },
    /// Files bound to a searched view changed, were bound or unbound:
    /// the first [`FILES_NAMED`] `original_path`s by id (the id when the
    /// file is gone), and how many more.
    Files {
        paths: Vec<String>,
        more: usize,
    },
    /// Files bound to a searched view without a `content_hash`: the first
    /// [`FILES_NAMED`] `original_path`s by id, and how many more.
    NotLoaded {
        paths: Vec<String>,
        more: usize,
    },
    /// The overall fingerprint differs but no recorded part does.
    Unrecorded,
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Cause::Engine => write!(f, "search engine changed"),
            Cause::Profile => write!(f, "search profile changed"),
            Cause::Realisations => write!(f, "realisations changed"),
            Cause::Views => write!(f, "views added or removed, or their search inclusion changed"),
            Cause::View { name: Some(name), .. } => write!(f, "view '{name}' changed"),
            Cause::View { id, name: None } => write!(f, "view #{id} (removed)"),
            Cause::Files { paths, more } => write_paths(f, "files changed", paths, *more),
            Cause::NotLoaded { paths, more } => write_paths(f, "files not loaded", paths, *more),
            Cause::Unrecorded => write!(f, "the recorded inputs of the index are incomplete"),
        }
    }
}

pub fn write_paths(f: &mut fmt::Formatter<'_>, label: &str, paths: &[String], more: usize) -> fmt::Result {
    write!(f, "{label}: {}", paths.join(", "))?;
    if more > 0 {
        write!(f, " and {more} more")?;
    }
    Ok(())
}

/// The status of the project's search index: [`IndexStatus::Missing`]
/// without a `search_index_meta` row, whatever the inputs;
/// [`IndexStatus::Current`] when the fingerprint of the current inputs
/// equals the stored one; otherwise [`IndexStatus::OutOfDate`], with a
/// cause per fingerprint part that differs from the stored part or that
/// only one side has, and one naming the bound files without a
/// `content_hash`.
///
/// Every read is inside one savepoint, so it sees one snapshot; outside a
/// transaction the savepoint is a deferred read transaction. It blocks for
/// O(`route_map` rows + `driven_cell` rows + bound files): a web caller
/// runs it off the async runtime.
pub fn status(conn: &Connection) -> Result<IndexStatus, IrError> {
    in_savepoint(conn, "search_index_status", status_in_snapshot)
}

/// One line per view that sets `finder.free_text` while the project's
/// search cannot answer it: the view is left out of search (`search.exclude`),
/// or the index is missing or out of date. The index status is read once,
/// and only when a view sets `finder.free_text`. A view whose finder does
/// not resolve is skipped: the config checks report it.
pub fn free_text_problems(conn: &Connection) -> Result<Vec<String>, IrError> {
    let mut set = Vec::new();
    for (view_id, slug) in super::super::db::list_views_with_names_in_conn(conn)? {
        let has = view_config::resolve_finder(conn, view_id)
            .ok()
            .flatten()
            .is_some_and(|f| f.free_text.is_some());
        if has {
            set.push((view_id, slug));
        }
    }
    if set.is_empty() {
        return Ok(Vec::new());
    }
    let index = status(conn)?;
    let mut out = Vec::new();
    for (view_id, slug) in set {
        let reason = if view_config::resolve_search_excluded(conn, view_id)? {
            "the view is excluded from search"
        } else {
            match index {
                IndexStatus::Missing => "the search index is missing",
                IndexStatus::OutOfDate { .. } => "the search index is out of date",
                IndexStatus::Current(_) => continue,
            }
        };
        out.push(format!("view '{slug}': finder.free_text is set but {reason}"));
    }
    Ok(out)
}

/// Runs `f` inside a savepoint, so every read in it sees one snapshot.
pub fn in_savepoint<T>(
    conn: &Connection,
    name: &str,
    f: impl FnOnce(&Connection) -> Result<T, IrError>,
) -> Result<T, IrError> {
    conn.execute_batch(&format!("SAVEPOINT {name}"))?;
    let result = f(conn);
    let released = conn.execute_batch(&format!("RELEASE {name}"));
    let result = result?;
    released?;
    Ok(result)
}

/// The index status, and beside it the conditions of the project's search
/// dimensions in the searched views. They do not make the index out of
/// date: they are read at query time, and only a project with an index
/// has a filter UI, so a missing index reports none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    pub index: IndexStatus,
    pub dimension_problems: Vec<DimensionProblem>,
    /// The filters view-scoped searches offer without a value in their
    /// view; reported, not a problem: the filter is not shown.
    pub scoped_filters_without_values: Vec<ScopedFilterWithoutValue>,
    /// Why the dimensions could not be read, when they could not; the
    /// index status is reported regardless.
    pub dimension_error: Option<String>,
}

/// `Ok` unless the index is out of date, which is
/// [`IrError::SearchIndexOutOfDate`] with its causes.
pub fn ensure_publishable(conn: &Connection) -> Result<(), IrError> {
    match status(conn)? {
        IndexStatus::OutOfDate { causes, .. } => Err(IrError::SearchIndexOutOfDate { causes }),
        IndexStatus::Missing | IndexStatus::Current(_) => Ok(()),
    }
}

fn status_in_snapshot(conn: &Connection) -> Result<IndexStatus, IrError> {
    let meta = conn
        .query_row(
            "SELECT fingerprint, built_at, segment_count, row_count, term_count, cap_count \
             FROM search_index_meta WHERE id = 1",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    [r.get::<_, i64>(2)?, r.get(3)?, r.get(4)?, r.get(5)?],
                ))
            },
        )
        .optional()?;
    let Some((stored, built_at, [segment_count, row_count, term_count, cap_count])) = meta else {
        return Ok(IndexStatus::Missing);
    };
    let index = BuiltIndex {
        built_at,
        segment_count: segment_count as u64,
        row_count: row_count as u64,
        term_count: term_count as u64,
        cap_count: cap_count as u64,
        diagnostics: stored_diagnostics(conn)?,
    };
    let current = inputs(conn)?;
    if current.not_loaded.is_empty() && overall(&current.parts) == stored {
        return Ok(IndexStatus::Current(index));
    }
    let causes = causes(conn, &current)?;
    Ok(IndexStatus::OutOfDate { index, causes })
}

/// The causes, in the parts' order, then the files without a
/// `content_hash`; [`Cause::Unrecorded`] when nothing else differs.
fn causes(conn: &Connection, current: &Inputs) -> Result<Vec<Cause>, IrError> {
    let stored: BTreeMap<Part, String> = conn
        .prepare("SELECT part, digest FROM search_index_inputs")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?
        .filter_map(|row| match row {
            Ok((name, digest)) => Part::parse(&name).map(|part| Ok((part, digest))),
            Err(e) => Some(Err(e)),
        })
        .collect::<Result<_, _>>()?;
    let not_loaded: BTreeSet<i64> = current.not_loaded.iter().map(|(id, _)| *id).collect();

    let mut causes = Vec::new();
    let mut files = Vec::new();
    let all: BTreeSet<&Part> = stored.keys().chain(current.parts.keys()).collect();
    for &part in all {
        if stored.get(&part) == current.parts.get(&part) {
            continue;
        }
        match part {
            Part::Engine => causes.push(Cause::Engine),
            Part::Profile => causes.push(Cause::Profile),
            Part::Realisations => causes.push(Cause::Realisations),
            Part::Views => causes.push(Cause::Views),
            Part::View(id) => causes.push(Cause::View {
                id,
                name: conn
                    .query_row("SELECT name FROM views WHERE id = ?1", params![id], |r| r.get(0))
                    .optional()?,
            }),
            // A file without a `content_hash` is named once, below.
            Part::File(id) if not_loaded.contains(&id) => {}
            Part::File(id) => files.push(id),
        }
    }
    if !files.is_empty() {
        let mut paths = Vec::new();
        for &id in files.iter().take(FILES_NAMED) {
            let path: Option<String> = conn
                .query_row("SELECT original_path FROM source_files WHERE id = ?1", params![id], |r| {
                    r.get(0)
                })
                .optional()?;
            paths.push(path.unwrap_or_else(|| id.to_string()));
        }
        causes.push(Cause::Files { more: files.len() - paths.len(), paths });
    }
    if !current.not_loaded.is_empty() {
        let paths: Vec<String> = current
            .not_loaded
            .iter()
            .take(FILES_NAMED)
            .map(|(_, path)| path.clone())
            .collect();
        causes.push(Cause::NotLoaded { more: current.not_loaded.len() - paths.len(), paths });
    }
    if causes.is_empty() {
        causes.push(Cause::Unrecorded);
    }
    Ok(causes)
}

fn stored_diagnostics(conn: &Connection) -> Result<Vec<StoredDiagnostic>, IrError> {
    Ok(conn
        .prepare(
            "SELECT coalesce(v.name, CAST(d.view_id AS TEXT)), \
             coalesce(f.original_path, CAST(d.file_id AS TEXT)), d.segment_seq, d.message \
             FROM search_diagnostics d \
             LEFT JOIN views v ON v.id = d.view_id \
             LEFT JOIN source_files f ON f.id = d.file_id \
             ORDER BY d.rowid",
        )?
        .query_map([], |r| {
            let file: Option<String> = r.get(1)?;
            let segment_seq: Option<u32> = r.get(2)?;
            Ok(StoredDiagnostic {
                view: r.get(0)?,
                at: file.zip(segment_seq),
                message: r.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}
