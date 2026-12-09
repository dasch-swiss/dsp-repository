//! The reads of the loaded image maps; the format is `datei_core`'s, the
//! loader is `datei_store_build`'s.

use std::collections::BTreeMap;

pub use datei_core::ir::image_map::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::image_table::TableRow;
use crate::files::LogicalPath;

/// A loaded image map's registry row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedMap {
    pub id: i64,
    pub name: String,
    /// The logical path it was loaded from.
    pub original_path: String,
    /// Over the map's bytes and, in source order, each table's path and bytes.
    pub content_hash: String,
}

/// Every loaded image map, by name.
pub fn list(conn: &Connection) -> Result<Vec<LoadedMap>, IrError> {
    let mut stmt = conn.prepare("SELECT id, name, original_path, content_hash FROM image_map ORDER BY name")?;
    let rows = stmt.query_map([], |r| {
        Ok(LoadedMap {
            id: r.get(0)?,
            name: r.get(1)?,
            original_path: r.get(2)?,
            content_hash: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The map `map_id` as it was loaded.
pub fn read(conn: &Connection, map_id: i64) -> Result<ImageMap, IrError> {
    let stored = |_: Problem| IrError::Invariant("a stored image map template is valid");
    let mut stmt = conn.prepare(
        "SELECT name, iiif_version, template, table_path, label, licence, permalink \
         FROM image_map_source WHERE map_id = ?1 ORDER BY source_idx",
    )?;
    let raw = stmt
        .query_map(params![map_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut sources = Vec::new();
    for (name, version, template, table, label, licence, permalink) in raw {
        let allowed = Placeholder::of_source(table.is_some());
        sources.push(Source {
            name,
            iiif_version: IiifVersion::from_number(version)
                .ok_or(IrError::Invariant("a stored iiif_version is 2 or 3"))?,
            template: UrlTemplate::new(&template, allowed).map_err(stored)?,
            table: table.as_deref().map(LogicalPath::new).transpose()?,
            label,
            licence,
            permalink: permalink
                .as_deref()
                .map(|p| UrlTemplate::new(p, allowed))
                .transpose()
                .map_err(stored)?,
        });
    }

    let mut stmt = conn.prepare(
        "SELECT name, selector, key_parts, source, role, scope, streams, label, fallback \
         FROM image_map_rule WHERE map_id = ?1 ORDER BY rule_idx",
    )?;
    let raw = stmt
        .query_map(params![map_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut rules = Vec::new();
    for (name, selector, key, source, role, scope, streams, label, fallback) in raw {
        rules.push(Rule {
            name,
            selector,
            key: serde_json::from_str(&key)?,
            source,
            role,
            scope: Scope::from_name(&scope).ok_or(IrError::Invariant("a stored scope is milestone or element"))?,
            streams: serde_json::from_str(&streams)?,
            label,
            fallback,
        });
    }
    Ok(ImageMap { sources, rules })
}

/// The rows of each table of the map `map_id`, by source name, in file order.
pub fn table_rows(conn: &Connection, map_id: i64) -> Result<BTreeMap<String, Vec<TableRow>>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT s.name, t.line, t.key, t.value, t.label \
         FROM image_map_table_row t \
         JOIN image_map_source s ON s.map_id = t.map_id AND s.source_idx = t.source_idx \
         WHERE t.map_id = ?1 ORDER BY t.source_idx, t.row_idx",
    )?;
    let mut out: BTreeMap<String, Vec<TableRow>> = BTreeMap::new();
    for row in stmt.query_map(params![map_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            TableRow {
                line: r.get::<_, i64>(1)? as usize,
                key: r.get(2)?,
                value: r.get(3)?,
                label: r.get(4)?,
            },
        ))
    })? {
        let (source, row) = row?;
        out.entry(source).or_default().push(row);
    }
    Ok(out)
}
