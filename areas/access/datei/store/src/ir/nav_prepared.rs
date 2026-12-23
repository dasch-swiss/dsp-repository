//! Prepared navigation: the painted rows of the published views' DaTEI
//! tables, stored so a reading page places the current entry without
//! scanning the text.
//!
//! The rows are what the table painter produces before the current entry,
//! the carried query suffix and the panel's group state are applied (see
//! `viewer::dt_printer`). They are derived state: written by
//! `viewer::nav_prepare::prepare`, freed by [`clear`], and used only while
//! the fingerprint of [`status`] is current.
//!
//! # The fingerprint
//!
//! A SHA-256 over every input the painted rows are read from, in named
//! parts, in the encoding of the other derived indexes:
//!
//! - `engine`: [`NAV_ENGINE_VERSION`].
//! - `registers`: the project's declared registers, which the entity links of a node part resolve
//!   into.
//! - `images`: the bound images by content (`image_anchor` with its `image`) and their sources'
//!   labels and licences.
//! - `views`: the published views, by id and name.
//! - `view:<id>`, per published view: its name, unit model and chunking; every `view_config` row;
//!   each table definition (the table row, its rows and cells); its viewers (`view.image_viewers`)
//!   by name and roles, which an `iiif_image` part's links target; its bound files with kind and
//!   bind order; its chunks (`route_map`), their order (`chunk_orders`) and labels
//!   (`chunk_labels`); its driving file's windows (`driven_window`) and, per window, the durable
//!   ids of the nodes its cells resolve to (`driven_cell`).
//! - `file:<id>`, per TEI file bound to a published view: its `content_hash` and `original_path` (a
//!   file's name is read by `file` conditions).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use datei_core::ir::nav_prepared::*;
use rusqlite::{params, Connection, OptionalExtension};

use super::db::published_views_in_conn;
use super::dt_tables;
use super::error::IrError;
use super::fingerprint_encoder::Encoder;
use super::search_index::{in_savepoint, write_paths, FILES_NAMED};
use super::types::{DtTableId, ViewId};
use super::view_config::{self, UnitModel};
use super::view_files::{self, ViewFileKind};

/// The version of the painted rows' shape and of the painter that writes
/// them; a change to either bumps it.
pub const NAV_ENGINE_VERSION: u32 = 5;

/// `nav_prepared_*.unit_pos` of a table that paints the same rows in
/// every unit.
pub const EVERY_UNIT: i64 = -1;

/// The prepared rows of `table_id` of `view` for the unit at `unit`;
/// `None` when the table is not prepared or `accepts` refuses it. `accepts`
/// sees the table's header (its `rows` empty) before any row is read, so a
/// refused table costs one query.
pub fn load_table(
    conn: &impl crate::Reads,
    view: ViewId,
    table_id: DtTableId,
    unit: usize,
    accepts: impl FnOnce(&PreparedTable) -> bool,
) -> Result<Option<PreparedTable>, IrError> {
    let conn = crate::handle::conn(conn);
    let Some((key, name, guard, reference_bound, claimed)) = conn
        .prepare_cached(
            "SELECT unit_pos, name, guard, reference_bound, claimed_ids FROM nav_prepared_tables \
             WHERE view_id = ?1 AND table_id = ?2 AND unit_pos IN (?3, ?4) \
             ORDER BY unit_pos DESC LIMIT 1",
        )?
        .query_row(params![view.0, table_id.0, EVERY_UNIT, unit as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .optional()?
    else {
        return Ok(None);
    };
    let claimed_ids = serde_json::from_str(&claimed)
        .map_err(|_| IrError::Invariant("a prepared table's claimed ids are not JSON"))?;
    let mut table = PreparedTable { name, guard, reference_bound, claimed_ids, rows: Vec::new() };
    if !accepts(&table) {
        return Ok(None);
    }
    let mut stmt = conn.prepare_cached(
        "SELECT row_token, level, durable_id, unit_target, cells FROM nav_prepared_rows \
         WHERE view_id = ?1 AND table_id = ?2 AND unit_pos = ?3 ORDER BY ord",
    )?;
    table.rows = stmt
        .query_map(params![view.0, table_id.0, key], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?
        .map(|row| {
            let (row_token, level, durable_id, unit_pos, cells) = row?;
            Ok(PreparedRow {
                row_token,
                level,
                durable_id,
                unit_pos: unit_pos.map(|p| p as usize),
                cells: serde_json::from_str(&cells)
                    .map_err(|_| IrError::Invariant("a prepared row's cells are not JSON"))?,
            })
        })
        .collect::<Result<Vec<_>, IrError>>()?;
    Ok(Some(table))
}

pub fn overall(parts: &BTreeMap<String, String>) -> String {
    let mut e = Encoder::new();
    e.list(parts.len());
    for (part, digest) in parts {
        e.str(part);
        e.str(digest);
    }
    e.finish()
}

/// The parts of the fingerprint of the current inputs.
pub fn inputs(conn: &Connection) -> Result<BTreeMap<String, String>, IrError> {
    let mut parts = BTreeMap::new();

    let mut e = Encoder::new();
    e.int(i64::from(NAV_ENGINE_VERSION));
    parts.insert("engine".to_string(), e.finish());

    let mut e = Encoder::new();
    let registers = super::registers::read(conn)?;
    e.str(&serde_json::to_string(&registers).expect("registers serialise"));
    parts.insert("registers".to_string(), e.finish());

    let mut e = Encoder::new();
    for sql in [
        "SELECT m.name, s.name, s.label, s.licence FROM image_map_source s \
         JOIN image_map m ON m.id = s.map_id ORDER BY m.name, s.source_idx",
        // By content, not by `image.id`, which a resolve may renumber.
        "SELECT a.node_id, m.name, i.source, i.key, i.value, a.role, i.service_url, i.full_url, i.permalink, \
                i.label, a.source_file_id, a.stream_root, a.ordinal, a.governs_from, a.governs_to, a.label, \
                i.route_key \
         FROM image_anchor a JOIN image i ON i.id = a.image_id JOIN image_map m ON m.id = i.map_id \
         ORDER BY a.node_id, m.name, i.source, i.key, i.value, a.role",
    ] {
        encode_rows(conn, &mut e, sql)?;
    }
    parts.insert("images".to_string(), e.finish());

    let mut e = Encoder::new();
    e.str(&serde_json::to_string(&view_config::resolve_realisations(conn)?).expect("realisations serialise"));
    parts.insert("realisations".to_string(), e.finish());

    let views = published_views_in_conn(conn)?;
    let mut e = Encoder::new();
    e.list(views.len());
    for (id, name, _) in &views {
        e.int(id.0);
        e.str(name);
    }
    parts.insert("views".to_string(), e.finish());

    let mut files: BTreeSet<i64> = BTreeSet::new();
    for (view, name, _) in &views {
        let mut e = Encoder::new();
        e.str(name);
        e.str(match view_config::resolve_unit_model(conn, *view)? {
            UnitModel::Chunks => "chunks",
            UnitModel::Whole => "whole",
            UnitModel::DrivenWindows => "driven_windows",
        });
        e.str(view_config::resolve_chunking(conn, *view)?.as_sql());

        let config: Vec<(String, String)> = conn
            .prepare("SELECT key, value FROM view_config WHERE view_id = ?1 ORDER BY key")?
            .query_map(params![view.0], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        e.list(config.len());
        for (key, value) in &config {
            e.str(key);
            e.str(value);
        }

        let tables = dt_tables::list_tables(conn, *view)?;
        e.list(tables.len());
        for table in &tables {
            e.int(table.id.0);
            let def = dt_tables::get_definition(conn, table.id)?;
            e.str(&serde_json::to_string(&def).expect("a definition serialises"));
        }

        let viewers = super::image_viewer::trigger_context(conn, *view)?.viewers;
        e.list(viewers.len());
        for viewer in &viewers {
            e.str(&viewer.name);
            e.str(&serde_json::to_string(&viewer.roles).expect("roles serialise"));
        }

        let bindings = view_files::list_bindings(conn, *view)?;
        e.list(bindings.len());
        for b in &bindings {
            e.int(b.source_file_id.0);
            e.str(b.kind.as_sql());
            e.int(i64::from(b.sort_index));
            if b.kind == ViewFileKind::Tei {
                files.insert(b.source_file_id.0);
            }
        }

        for sql in [
            "SELECT chunk_idx, root_node_id, doc_order_end FROM route_map \
             WHERE view_id = ?1 ORDER BY chunk_idx",
            "SELECT order_index, root_node_id, 0 FROM chunk_orders \
             WHERE view_id = ?1 ORDER BY order_index",
        ] {
            let rows: Vec<(i64, i64, i64)> = conn
                .prepare(sql)?
                .query_map(params![view.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            e.list(rows.len());
            for (a, b, c) in rows {
                e.int(a);
                e.int(b);
                e.int(c);
            }
        }
        let labels: Vec<(i64, String)> = conn
            .prepare(
                "SELECT root_node_id, label FROM chunk_labels \
                 WHERE view_id = ?1 ORDER BY root_node_id",
            )?
            .query_map(params![view.0], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        e.list(labels.len());
        for (root, label) in &labels {
            e.int(*root);
            e.str(label);
        }
        let windows: Vec<(String, i64, Option<String>)> = conn
            .prepare(
                "SELECT window_id, window_idx, label FROM driven_window \
                 WHERE view_id = ?1 ORDER BY window_idx, window_id",
            )?
            .query_map(params![view.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        e.list(windows.len());
        for (id, idx, label) in &windows {
            e.str(id);
            e.int(*idx);
            e.opt_str(label.as_deref());
        }
        // By durable id, which the prepared rows name; a reload may renumber
        // `node_id`. An unresolved cell is in no window.
        let held: Vec<(String, Option<String>)> = conn
            .prepare(
                "SELECT DISTINCT c.window_id, n.durable_id FROM driven_cell c \
                 JOIN nodes n ON n.id = c.node_id WHERE c.view_id = ?1 \
                 ORDER BY c.window_id, n.durable_id",
            )?
            .query_map(params![view.0], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        e.list(held.len());
        for (window_id, durable_id) in &held {
            e.str(window_id);
            e.opt_str(durable_id.as_deref());
        }
        parts.insert(format!("view:{}", view.0), e.finish());
    }

    let mut file = conn.prepare("SELECT content_hash, original_path FROM source_files WHERE id = ?1")?;
    for id in files {
        let (content_hash, path): (Option<String>, Option<String>) =
            file.query_row(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut e = Encoder::new();
        e.opt_str(content_hash.as_deref());
        e.opt_str(path.as_deref());
        parts.insert(format!("file:{id}"), e.finish());
    }
    Ok(parts)
}

/// Every row of `sql`, each column as text or NULL. Runs `sql` twice, to
/// count the rows and to read them, so no row is held in memory.
fn encode_rows(conn: &Connection, e: &mut Encoder, sql: &str) -> Result<(), IrError> {
    let count: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM ({sql})"), [], |r| r.get(0))?;
    e.list(count as usize);
    let mut stmt = conn.prepare(sql)?;
    let columns = stmt.column_count();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        for i in 0..columns {
            match row.get_ref(i)? {
                rusqlite::types::ValueRef::Null => e.opt_str(None),
                rusqlite::types::ValueRef::Integer(n) => e.opt_str(Some(&n.to_string())),
                _ => e.opt_str(Some(&row.get::<_, String>(i)?)),
            }
        }
    }
    Ok(())
}

/// Whether the preparation is built, and from the current inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavStatus {
    /// Nothing is prepared.
    Missing,
    /// The rows were prepared from the current inputs.
    Current { built_at: String },
    /// The inputs differ from those the rows were prepared from; `causes`
    /// is never empty.
    OutOfDate { built_at: String, causes: Vec<Cause> },
}

/// Why the preparation is out of date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    Engine,
    /// The project's registers were declared, changed or removed.
    Registers,
    /// The images bound to the edition changed: a map was loaded, removed or
    /// resolved again.
    Images,
    /// Views were added or removed, or published or unpublished.
    Views,
    /// A published view's tables, configuration, files, chunks, windows or
    /// the nodes its cells resolve to;
    /// `name` is the view's current name, `None` when the view is gone.
    View {
        id: i64,
        name: Option<String>,
    },
    /// The first [`FILES_NAMED`] files bound to a published view that
    /// changed, were bound or unbound (the id when the file is gone), and
    /// how many more.
    Files {
        paths: Vec<String>,
        more: usize,
    },
    /// The overall fingerprint differs but no recorded part does.
    Unrecorded,
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Cause::Engine => write!(f, "navigation engine changed"),
            Cause::Registers => write!(f, "registers changed"),
            Cause::Images => write!(f, "images changed"),
            Cause::Views => write!(f, "views added, removed, published or unpublished"),
            Cause::View { name: Some(name), .. } => write!(f, "view '{name}' changed"),
            Cause::View { id, name: None } => write!(f, "view #{id} (removed)"),
            Cause::Files { paths, more } => write_paths(f, "files changed", paths, *more),
            Cause::Unrecorded => write!(f, "the recorded inputs are incomplete"),
        }
    }
}

/// The status of the prepared navigation: [`NavStatus::Missing`] without a
/// `nav_prepared_meta` row, [`NavStatus::Current`] when the fingerprint of
/// the current inputs equals the stored one, else
/// [`NavStatus::OutOfDate`] with a cause per differing part. Reads in one
/// snapshot.
pub fn status(conn: &Connection) -> Result<NavStatus, IrError> {
    in_savepoint(conn, "nav_prepared_status", |conn| {
        let Some((stored, built_at)) = conn
            .query_row("SELECT fingerprint, built_at FROM nav_prepared_meta WHERE id = 1", [], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?
        else {
            return Ok(NavStatus::Missing);
        };
        let current = inputs(conn)?;
        if overall(&current) == stored {
            return Ok(NavStatus::Current { built_at });
        }
        let recorded: BTreeMap<String, String> = conn
            .prepare("SELECT part, digest FROM nav_prepared_inputs")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut causes = Vec::new();
        let mut files = Vec::new();
        let all: BTreeSet<&String> = recorded.keys().chain(current.keys()).collect();
        for part in all {
            if recorded.get(part) == current.get(part) {
                continue;
            }
            match part.split_once(':') {
                None if part == "engine" => causes.push(Cause::Engine),
                None if part == "registers" => causes.push(Cause::Registers),
                None if part == "images" => causes.push(Cause::Images),
                None => causes.push(Cause::Views),
                Some(("view", id)) => {
                    let id: i64 = id.parse().unwrap_or_default();
                    causes.push(Cause::View {
                        id,
                        name: conn
                            .query_row("SELECT name FROM views WHERE id = ?1", params![id], |r| r.get(0))
                            .optional()?,
                    });
                }
                Some((_, id)) => files.push(id.parse::<i64>().unwrap_or_default()),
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
        if causes.is_empty() {
            causes.push(Cause::Unrecorded);
        }
        Ok(NavStatus::OutOfDate { built_at, causes })
    })
}

/// `Ok` when publishing may ship the preparation: it is current, or
/// nothing is prepared and no published view has a table to prepare.
/// Otherwise [`IrError::NavigationOutOfDate`] or
/// [`IrError::NavigationNotPrepared`].
pub fn ensure_publishable(conn: &Connection) -> Result<(), IrError> {
    match status(conn)? {
        NavStatus::Current { .. } => Ok(()),
        NavStatus::OutOfDate { causes, .. } => Err(IrError::NavigationOutOfDate { causes }),
        NavStatus::Missing => {
            for (view, _, _) in published_views_in_conn(conn)? {
                if !dt_tables::list_tables(conn, view)?.is_empty() {
                    return Err(IrError::NavigationNotPrepared);
                }
            }
            Ok(())
        }
    }
}
