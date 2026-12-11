//! The reads of the bound images, which `ir::image_resolve` in
//! `datei-store-build` writes: the ranges a unit covers, the images whose
//! governed range overlaps them, and the images whose range contains each
//! of a set of nodes. Both image reads are interval reads on
//! `image_anchor`'s own index; neither reads `nodes`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub use datei_core::ir::image_query::*;
use rusqlite::{params, Connection, OptionalExtension};

use super::error::IrError;
use super::query::{name_placeholders, IN_CLAUSE_CHUNK};
use super::types::{NodeId, SourceFileId, ViewId};
use super::view_config::{resolve_unit_model, UnitModel};
use super::view_files::{list_bindings, ViewFileKind};

/// `[from, to]` in the `doc_order` of one file, inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileRange {
    pub source_file_id: SourceFileId,
    pub from: i64,
    pub to: i64,
}

/// The ranges the unit at `position` of the view's display order covers,
/// in `view_files.sort_index` order: a chunk's `[root, doc_order_end]`
/// (a preamble the first chunk absorbs included, since that chunk is
/// rooted at the file root); for a view with no chunking each bound file
/// whole; for a driven window each cell node's subtree, merged per file.
/// The unit is the `position`th in display order, as the list readers
/// number them (`list_route_map_ordered`, `list_driven_windows_ordered`):
/// one read walks `idx_chunk_orders_order` or `idx_driven_window_order` to
/// it, since `order_index` may have gaps.
pub fn unit_ranges(conn: &impl crate::Reads, view_id: ViewId, position: usize) -> Result<Vec<FileRange>, IrError> {
    let conn = crate::handle::conn(conn);
    let not_found = || IrError::not_found(format!("unit {position}"));
    let position = i64::try_from(position).map_err(|_| not_found())?;
    match resolve_unit_model(conn, view_id)? {
        UnitModel::Chunks => {
            let range = conn
                .query_row(
                    "SELECT n.source_file_id, n.doc_order, rm.doc_order_end \
                     FROM chunk_orders co \
                     JOIN route_map rm ON rm.view_id = co.view_id AND rm.root_node_id = co.root_node_id \
                     JOIN nodes n ON n.id = co.root_node_id \
                     WHERE co.view_id = ?1 ORDER BY co.order_index LIMIT 1 OFFSET ?2",
                    params![view_id.0, position],
                    |r| {
                        Ok(FileRange {
                            source_file_id: SourceFileId(r.get(0)?),
                            from: r.get(1)?,
                            to: r.get(2)?,
                        })
                    },
                )
                .optional()?
                .ok_or_else(not_found)?;
            Ok(vec![range])
        }
        UnitModel::Whole => {
            if position != 0 {
                return Err(not_found());
            }
            let mut stmt = conn.prepare_cached(
                "SELECT subtree_end FROM nodes \
                 WHERE source_file_id = ?1 AND parent_id IS NULL AND kind = 'element'",
            )?;
            let mut files: Vec<_> = tei_files(conn, view_id)?.into_iter().collect();
            files.sort_by_key(|&(file, sort_index)| (sort_index, file.0));
            let mut out = Vec::new();
            for (file, _) in files {
                let mut rows = stmt.query(params![file.0])?;
                if let Some(row) = rows.next()? {
                    out.push(FileRange { source_file_id: file, from: 0, to: row.get(0)? });
                }
            }
            Ok(out)
        }
        UnitModel::DrivenWindows => {
            let window: String = conn
                .query_row(
                    "SELECT window_id FROM driven_window WHERE view_id = ?1 \
                     ORDER BY window_idx, window_id LIMIT 1 OFFSET ?2",
                    params![view_id.0, position],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(not_found)?;
            let mut stmt = conn.prepare_cached(
                "SELECT n.source_file_id, n.doc_order, n.subtree_end \
                 FROM driven_cell c JOIN nodes n ON n.id = c.node_id \
                 WHERE c.view_id = ?1 AND c.window_id = ?2",
            )?;
            let mut cells: Vec<FileRange> = stmt
                .query_map(params![view_id.0, window], |r| {
                    Ok(FileRange {
                        source_file_id: SourceFileId(r.get(0)?),
                        from: r.get(1)?,
                        to: r.get(2)?,
                    })
                })?
                .collect::<Result<_, _>>()?;
            let order = tei_files(conn, view_id)?;
            let rank = |sf: SourceFileId| order.get(&sf).copied().unwrap_or(i64::MAX);
            cells.sort_by_key(|r| (rank(r.source_file_id), r.source_file_id.0, r.from));
            let mut merged: Vec<FileRange> = Vec::new();
            for cell in cells {
                match merged.last_mut() {
                    Some(last) if last.source_file_id == cell.source_file_id && cell.from <= last.to + 1 => {
                        last.to = last.to.max(cell.to);
                    }
                    _ => merged.push(cell),
                }
            }
            Ok(merged)
        }
    }
}

/// The view's TEI files and their `view_files.sort_index`.
fn tei_files(conn: &Connection, view_id: ViewId) -> Result<HashMap<SourceFileId, i64>, IrError> {
    Ok(list_bindings(conn, view_id)?
        .into_iter()
        .filter(|b| b.kind == ViewFileKind::Tei)
        .map(|b| (b.source_file_id, i64::from(b.sort_index)))
        .collect())
}

/// The columns of a bound image, then the order keys.
const SELECT: &str = "SELECT i.id, a.role, i.service_url, i.full_url, i.permalink, \
            COALESCE(i.label, a.label), s.label, s.licence, a.governs_from, m.name, a.ordinal, \
            a.governs_to, i.route_key, a.number \
     FROM image_anchor a INDEXED BY idx_image_anchor_range \
     JOIN image i ON i.id = a.image_id \
     JOIN image_map m ON m.id = i.map_id \
     JOIN image_map_source s ON s.map_id = i.map_id AND s.name = i.source";

/// The images of the main-stream anchors whose governed range overlaps
/// one of `ranges` (closed intervals: `governs_from <= to` and
/// `governs_to >= from`), each image once, in the order of `ranges` (as
/// [`unit_ranges`] gives them), then the anchor's `doc_order`, the map's
/// name, then rule and table-row order.
pub fn images_in_range(conn: &impl crate::Reads, ranges: &[FileRange]) -> Result<Vec<BoundImage>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare_cached(&format!(
        "{SELECT} \
         WHERE a.source_file_id = ?1 AND a.governs_from <= ?3 AND a.governs_to >= ?2 \
           AND a.stream_root IS NULL \
         ORDER BY a.governs_from, m.name, a.ordinal"
    ))?;
    let mut found = Vec::new();
    for (at, range) in ranges.iter().enumerate() {
        for row in stmt.query_map(params![range.source_file_id.0, range.from, range.to], read_row)? {
            let row = row?;
            found.push(((at, row.governs_from, row.map, row.ordinal), row.image));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(once_each(found.into_iter().map(|(_, image)| image)))
}

/// The images whose governed range contains each of `nodes`, of anchors in
/// any stream, each image once per node, ordered by the anchor's
/// `doc_order` (an enclosing range first), the map's name, then rule and
/// table-row order. One ordered range read per file: the anchors whose
/// range overlaps the span of that file's nodes, swept in `doc_order`. A
/// node no image governs, or that does not exist, is absent.
pub fn images_for_nodes(
    conn: &impl crate::Reads,
    nodes: &[NodeId],
) -> Result<HashMap<NodeId, Arc<[BoundImage]>>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut by_file: BTreeMap<i64, Vec<(i64, NodeId)>> = BTreeMap::new();
    for batch in nodes.chunks(IN_CLAUSE_CHUNK) {
        let mut stmt = conn.prepare(&format!(
            "SELECT id, source_file_id, doc_order FROM nodes WHERE id IN ({})",
            name_placeholders(batch.len())
        ))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(batch.iter().map(|n| n.0)), |r| {
            Ok((NodeId(r.get(0)?), r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
        })?;
        for row in rows {
            let (node, sf, at) = row?;
            by_file.entry(sf).or_default().push((at, node));
        }
    }
    let mut stmt = conn.prepare_cached(&format!(
        "{SELECT} \
         WHERE a.source_file_id = ?1 AND a.governs_from <= ?3 AND a.governs_to >= ?2 \
         ORDER BY a.governs_from, m.name, a.ordinal"
    ))?;
    let mut out = HashMap::new();
    for (sf, mut at) in by_file {
        at.sort_unstable();
        let (Some(&(from, _)), Some(&(to, _))) = (at.first(), at.last()) else {
            continue;
        };
        let anchors = stmt
            .query_map(params![sf, from, to], read_row)?
            .collect::<Result<Vec<_>, _>>()?;
        // `anchors` is in `governs_from` order, so an anchor joins `active`
        // once the sweep reaches its start and leaves it past its end; the
        // order within `active` stays the read's. Nodes under the same
        // anchors share one list.
        let mut next = 0;
        let mut active: Vec<usize> = Vec::new();
        let mut shared: Option<(Vec<usize>, Arc<[BoundImage]>)> = None;
        for (doc_order, node) in at {
            while next < anchors.len() && anchors[next].governs_from <= doc_order {
                active.push(next);
                next += 1;
            }
            active.retain(|&a| anchors[a].governs_to >= doc_order);
            if active.is_empty() {
                continue;
            }
            let images = match &shared {
                Some((ids, images)) if *ids == active => Arc::clone(images),
                _ => {
                    let images: Arc<[BoundImage]> =
                        Arc::from(once_each(active.iter().map(|&a| anchors[a].image.clone())));
                    shared = Some((active.clone(), Arc::clone(&images)));
                    images
                }
            };
            out.insert(node, images);
        }
    }
    Ok(out)
}

/// The image whose `route_key` is `key`, as a viewer of the view
/// `view_id` that shows `roles` (`None`: every role) can show it: anchored
/// in one of the view's TEI files in such a role. `None` for a key that is
/// not 16 lowercase hex digits, one no image holds and one out of the
/// view's or the roles' reach alike, so a request cannot tell them apart.
pub fn image_by_route_key(
    conn: &impl crate::Reads,
    view_id: ViewId,
    key: &str,
    roles: Option<&[String]>,
) -> Result<Option<BoundImage>, IrError> {
    if key.len() != 16 || !key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Ok(None);
    }
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare_cached(
        "SELECT i.id, a.role, i.service_url, i.full_url, i.permalink, \
                COALESCE(i.label, a.label), s.label, s.licence, i.route_key, a.number \
         FROM image i \
         JOIN image_anchor a ON a.image_id = i.id \
         JOIN view_files f ON f.source_file_id = a.source_file_id AND f.view_id = ?2 AND f.kind = 'tei' \
         JOIN image_map_source s ON s.map_id = i.map_id AND s.name = i.source \
         WHERE i.route_key = ?1 \
         ORDER BY a.source_file_id, a.governs_from, a.role",
    )?;
    let rows = stmt.query_map(params![key, view_id.0], |r| {
        Ok(BoundImage {
            id: r.get(0)?,
            role: r.get(1)?,
            service_url: r.get(2)?,
            full_url: r.get(3)?,
            permalink: r.get(4)?,
            label: r.get(5)?,
            source_label: r.get(6)?,
            licence: r.get(7)?,
            route_key: r.get(8)?,
            number: r.get(9)?,
        })
    })?;
    for image in rows {
        let image = image?;
        if roles.is_none_or(|roles| roles.contains(&image.role)) {
            return Ok(Some(image));
        }
    }
    Ok(None)
}

/// A read anchor: its image, then the order keys and its range's end.
struct Row {
    image: BoundImage,
    governs_from: i64,
    map: String,
    ordinal: i64,
    governs_to: i64,
}

fn read_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        image: BoundImage {
            id: r.get(0)?,
            role: r.get(1)?,
            service_url: r.get(2)?,
            full_url: r.get(3)?,
            permalink: r.get(4)?,
            label: r.get(5)?,
            source_label: r.get(6)?,
            licence: r.get(7)?,
            route_key: r.get(12)?,
            number: r.get(13)?,
        },
        governs_from: r.get(8)?,
        map: r.get(9)?,
        ordinal: r.get(10)?,
        governs_to: r.get(11)?,
    })
}

/// The first occurrence of each image, in the given order.
fn once_each(images: impl Iterator<Item = BoundImage>) -> Vec<BoundImage> {
    let mut seen = HashSet::new();
    images.filter(|image| seen.insert(image.id)).collect()
}
