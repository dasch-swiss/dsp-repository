//! The status of the field values: missing, current, or out of date with
//! the named causes, computed on demand against the current inputs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use rusqlite::{params, Connection, OptionalExtension};

use super::fingerprint::{inputs, overall, Inputs, Part};
use crate::ir::error::IrError;
use crate::ir::search_index::{in_savepoint, write_paths, FILES_NAMED};

/// What the stored values record about their build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltFields {
    pub built_at: String,
}

/// The field values against the current inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldsStatus {
    /// No build has run.
    Missing,
    /// The values were built from the current inputs.
    Current(BuiltFields),
    /// The inputs differ from those the values were built from; `causes`
    /// is never empty.
    OutOfDate { built: BuiltFields, causes: Vec<Cause> },
}

/// Why the field values are out of date. A view is named by its current
/// name, `None` when the view is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    Engine,
    /// A view's field definitions (what is read, not how it is named or
    /// offered) or its whitespace rules.
    Fields {
        id: i64,
        name: Option<String>,
    },
    /// A view's unit model, route map or bound files.
    Units {
        id: i64,
        name: Option<String>,
    },
    /// A view's unit labels.
    Labels {
        id: i64,
        name: Option<String>,
    },
    /// A view's unit order.
    Orders {
        id: i64,
        name: Option<String>,
    },
    /// Files bound to a view with fields changed, were bound or unbound:
    /// the first [`FILES_NAMED`] `original_path`s by id (the id when the
    /// file is gone), and how many more.
    Files {
        paths: Vec<String>,
        more: usize,
    },
    /// Files bound to a view with fields without a `content_hash`: the
    /// first [`FILES_NAMED`] `original_path`s by id, and how many more.
    NotLoaded {
        paths: Vec<String>,
        more: usize,
    },
    /// The overall fingerprint differs but no recorded part does.
    Unrecorded,
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let view = |f: &mut fmt::Formatter<'_>, what: &str, id: &i64, name: &Option<String>| match name {
            Some(name) => write!(f, "{what} of view '{name}' changed"),
            None => write!(f, "{what} of view #{id} (removed)"),
        };
        match self {
            Cause::Engine => write!(f, "field engine changed"),
            Cause::Fields { id, name } => view(f, "fields", id, name),
            Cause::Units { id, name } => view(f, "units", id, name),
            Cause::Labels { id, name } => view(f, "unit labels", id, name),
            Cause::Orders { id, name } => view(f, "unit order", id, name),
            Cause::Files { paths, more } => write_paths(f, "files changed", paths, *more),
            Cause::NotLoaded { paths, more } => write_paths(f, "files not loaded", paths, *more),
            Cause::Unrecorded => write!(f, "the recorded inputs of the fields are incomplete"),
        }
    }
}

/// The status of the project's field values: [`FieldsStatus::Missing`]
/// without a `field_meta` row, whatever the inputs;
/// [`FieldsStatus::Current`] when the fingerprint of the current inputs
/// equals the stored one; otherwise [`FieldsStatus::OutOfDate`], with a
/// cause per fingerprint part that differs from the stored part or that
/// only one side has, and one naming the bound files without a
/// `content_hash`.
///
/// Every read is inside one savepoint, so it sees one snapshot.
pub fn status(conn: &Connection) -> Result<FieldsStatus, IrError> {
    in_savepoint(conn, "fields_status", status_in_snapshot)
}

/// `Ok` unless the values are out of date, which is
/// [`IrError::FieldsOutOfDate`] with its causes.
pub fn ensure_publishable(conn: &Connection) -> Result<(), IrError> {
    match status(conn)? {
        FieldsStatus::OutOfDate { causes, .. } => Err(IrError::FieldsOutOfDate { causes }),
        FieldsStatus::Missing | FieldsStatus::Current(_) => Ok(()),
    }
}

fn status_in_snapshot(conn: &Connection) -> Result<FieldsStatus, IrError> {
    let meta: Option<(String, String)> = conn
        .query_row("SELECT fingerprint, built_at FROM field_meta WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    let Some((stored, built_at)) = meta else {
        return Ok(FieldsStatus::Missing);
    };
    let built = BuiltFields { built_at };
    let current = inputs(conn)?;
    if current.not_loaded.is_empty() && overall(&current.parts) == stored {
        return Ok(FieldsStatus::Current(built));
    }
    let causes = causes(conn, &current)?;
    Ok(FieldsStatus::OutOfDate { built, causes })
}

/// The causes, in the parts' order, then the files without a
/// `content_hash`; [`Cause::Unrecorded`] when nothing else differs.
fn causes(conn: &Connection, current: &Inputs) -> Result<Vec<Cause>, IrError> {
    let stored: BTreeMap<Part, String> = conn
        .prepare("SELECT part, digest FROM field_inputs")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?
        .filter_map(|row| match row {
            Ok((name, digest)) => Part::parse(&name).map(|part| Ok((part, digest))),
            Err(e) => Some(Err(e)),
        })
        .collect::<Result<_, _>>()?;
    let not_loaded: BTreeSet<i64> = current.not_loaded.iter().map(|(id, _)| *id).collect();
    let view_name = |id: i64| -> Result<Option<String>, IrError> {
        Ok(conn
            .query_row("SELECT name FROM views WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?)
    };

    let mut causes = Vec::new();
    let mut files = Vec::new();
    let all: BTreeSet<&Part> = stored.keys().chain(current.parts.keys()).collect();
    for &part in all {
        if stored.get(&part) == current.parts.get(&part) {
            continue;
        }
        match part {
            Part::Engine => causes.push(Cause::Engine),
            Part::Fields(id) => causes.push(Cause::Fields { id, name: view_name(id)? }),
            Part::Units(id) => causes.push(Cause::Units { id, name: view_name(id)? }),
            Part::Labels(id) => causes.push(Cause::Labels { id, name: view_name(id)? }),
            Part::Orders(id) => causes.push(Cause::Orders { id, name: view_name(id)? }),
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
