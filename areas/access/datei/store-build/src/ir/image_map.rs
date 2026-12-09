//! The writes of `ir/image_map`; its reads are `datei_store`'s.

use std::collections::HashMap;

pub use datei_store::ir::image_map::*;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use super::error::IrError;
use super::image_resolve::{self, ImageMapReport};
use super::image_table;
use crate::files::{FileRole, LogicalPath, ProjectFiles};

/// What one [`load`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadReport {
    pub map_id: i64,
    pub sources: usize,
    pub rules: usize,
    /// Rows of every table together.
    pub table_rows: usize,
    /// What resolving the map over every file found.
    pub resolve: ImageMapReport,
}

/// Loads the image map at `path` and every table its sources name, through
/// `files`, replacing whatever `name` held before; runs in the caller's
/// transaction. A map that breaks the format, or names a table the layout
/// does not list as an `image-table`, is refused with every problem it has
/// ([`IrError::ImageMap`]); a sound map's tables are then refused with
/// every problem they have. Either way nothing is written. A loaded map
/// is resolved over every file ([`image_resolve::resolve_map`]).
pub fn load(conn: &Connection, files: &ProjectFiles, name: &str, path: &LogicalPath) -> Result<LoadReport, IrError> {
    let text = files.read_text(path)?;
    let map = parse(path.as_str(), &text, |table| match files.layout().by_path(table) {
        None => Some(Problem::TableNotInLayout(table.to_string())),
        Some(e) if e.role != FileRole::ImageTable => {
            Some(Problem::TableWrongRole { path: table.to_string(), role: e.role.to_string() })
        }
        Some(_) => None,
    })?;

    let mut hash = Sha256::new();
    hash.update(text.as_bytes());
    let mut problems = Vec::new();
    let mut read: HashMap<&LogicalPath, Vec<image_table::TableRow>> = HashMap::new();
    let mut tables = Vec::new();
    for (source_idx, source) in map.sources.iter().enumerate() {
        let Some(table) = &source.table else {
            continue;
        };
        if !read.contains_key(table) {
            let csv = files.read_text(table)?;
            // NUL-separated, so no two sets of files hash alike.
            hash.update([0]);
            hash.update(table.as_str().as_bytes());
            hash.update([0]);
            hash.update(csv.as_bytes());
            let rows = image_table::parse(table.as_str(), &csv).unwrap_or_else(|e| {
                problems.extend(e.0);
                Vec::new()
            });
            read.insert(table, rows);
        }
        tables.push((source_idx, read[table].clone()));
    }
    if !problems.is_empty() {
        return Err(ImageMapErrors(problems).into());
    }

    clear(conn, name)?;
    conn.execute(
        "INSERT INTO image_map (name, original_path, content_hash) VALUES (?1, ?2, ?3)",
        params![name, path.as_str(), format!("{:x}", hash.finalize())],
    )?;
    let map_id = conn.last_insert_rowid();

    let mut stmt = conn.prepare(
        "INSERT INTO image_map_source \
         (map_id, source_idx, name, kind, iiif_version, template, table_path, label, licence, permalink) \
         VALUES (?1, ?2, ?3, 'iiif_image', ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    for (idx, s) in map.sources.iter().enumerate() {
        stmt.execute(params![
            map_id,
            idx as i64,
            s.name,
            s.iiif_version.as_number(),
            s.template.as_str(),
            s.table.as_ref().map(LogicalPath::as_str),
            s.label,
            s.licence,
            s.permalink.as_ref().map(UrlTemplate::as_str),
        ])?;
    }
    let mut stmt = conn.prepare(
        "INSERT INTO image_map_rule \
         (map_id, rule_idx, name, selector, key_parts, source, role, scope, streams, label, fallback) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    for (idx, r) in map.rules.iter().enumerate() {
        stmt.execute(params![
            map_id,
            idx as i64,
            r.name,
            r.selector,
            serde_json::to_string(&r.key)?,
            r.source,
            r.role,
            r.scope.as_str(),
            serde_json::to_string(&r.streams)?,
            r.label,
            r.fallback,
        ])?;
    }
    let mut stmt = conn.prepare(
        "INSERT INTO image_map_table_row (map_id, source_idx, row_idx, line, key, value, label) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    let mut table_rows = 0;
    for (source_idx, rows) in &tables {
        for (row_idx, row) in rows.iter().enumerate() {
            stmt.execute(params![
                map_id,
                *source_idx as i64,
                row_idx as i64,
                row.line as i64,
                row.key,
                row.value,
                row.label
            ])?;
        }
        table_rows += rows.len();
    }
    Ok(LoadReport {
        map_id,
        sources: map.sources.len(),
        rules: map.rules.len(),
        table_rows,
        resolve: image_resolve::resolve_map(conn, map_id)?,
    })
}

/// Removes the image map `name`, everything loaded with it and the images
/// it bound; whether there was one.
pub fn clear(conn: &Connection, name: &str) -> Result<bool, IrError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT a.source_file_id FROM image_anchor a \
         JOIN image i ON i.id = a.image_id JOIN image_map m ON m.id = i.map_id WHERE m.name = ?1",
    )?;
    let files = stmt
        .query_map(params![name], |r| r.get(0).map(super::types::SourceFileId))?
        .collect::<Result<Vec<_>, _>>()?;
    let cleared = conn.execute("DELETE FROM image_map WHERE name = ?1", params![name])? > 0;
    if cleared {
        // The other maps' anchors in those files close the gaps.
        for sf in files {
            image_resolve::number_anchors(conn, sf)?;
        }
        super::db::clear_built_indexes(conn)?;
    }
    Ok(cleared)
}
