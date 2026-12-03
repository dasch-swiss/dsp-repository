//! A view's units as the field build reads them: each route-map root with
//! its inclusive range, and where each file's `teiHeader` lies.

use std::collections::HashMap;

use rusqlite::Connection;

use crate::ir::route::list_route_map_ordered;
use crate::ir::{IrError, NodeId, ViewId};

/// One unit of a `Chunks` view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unit {
    /// Display position, from 1.
    pub position: usize,
    pub root: NodeId,
    pub file: i64,
    /// First `doc_order` of the unit: the root's.
    pub lo: i64,
    /// Last `doc_order` of the unit: the route map's `doc_order_end`.
    pub hi: i64,
    /// The unit holds the `teiHeader` elements in its range: it is a whole
    /// `TEI` (its root is a `TEI` and its range covers the root's subtree),
    /// or its root lies inside a `teiHeader`.
    pub holds_header: bool,
}

/// A view's units in display order and the `teiHeader` ranges of the files
/// they lie in.
#[derive(Debug)]
pub(crate) struct ViewUnits {
    pub units: Vec<Unit>,
    /// Per file, the `doc_order` ranges of its `teiHeader` elements (a
    /// `teiCorpus` file has one per `TEI`).
    pub headers: HashMap<i64, Vec<(i64, i64)>>,
}

impl ViewUnits {
    /// The element at `doc_order` of `file` lies inside a `teiHeader`.
    pub(crate) fn in_header(&self, file: i64, doc_order: i64) -> bool {
        self.headers
            .get(&file)
            .is_some_and(|ranges| ranges.iter().any(|&(a, b)| a <= doc_order && doc_order <= b))
    }
}

/// The units of the view's route map in display order, with the `teiHeader`
/// ranges of their files, each file's read once.
pub(crate) fn units(conn: &Connection, view_id: ViewId) -> Result<ViewUnits, IrError> {
    let chunks = list_route_map_ordered(conn, view_id)?;
    let ids = serde_json::to_string(&chunks.iter().map(|c| c.root_node_id.0).collect::<Vec<_>>())?;
    let mut roots: HashMap<i64, (i64, i64, i64, Option<String>)> = HashMap::with_capacity(chunks.len());
    {
        let mut stmt = conn.prepare_cached(
            "SELECT n.id, n.source_file_id, n.doc_order, n.subtree_end, n.element_name \
             FROM json_each(?1) j JOIN nodes n ON n.id = j.value",
        )?;
        let mut rows = stmt.query([&ids])?;
        while let Some(r) = rows.next()? {
            roots.insert(r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?));
        }
    }
    let mut units = Vec::with_capacity(chunks.len());
    for (i, chunk) in chunks.iter().enumerate() {
        let (file, lo, subtree_end, name) = roots
            .remove(&chunk.root_node_id.0)
            .ok_or_else(|| IrError::InvalidConfig(format!("route_map root {} is no node", chunk.root_node_id.0)))?;
        units.push(Unit {
            position: i + 1,
            root: chunk.root_node_id,
            file,
            lo,
            hi: chunk.doc_order_end,
            holds_header: name.as_deref() == Some("TEI") && chunk.doc_order_end == subtree_end,
        });
    }

    let mut files: Vec<i64> = units.iter().map(|u| u.file).collect();
    files.sort_unstable();
    files.dedup();
    let files = serde_json::to_string(&files)?;
    let mut headers: HashMap<i64, Vec<(i64, i64)>> = HashMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT n.source_file_id, n.doc_order, n.subtree_end \
         FROM json_each(?1) f \
         JOIN nodes n INDEXED BY idx_nodes_source_element_doc_order \
           ON n.source_file_id = f.value AND n.element_name = 'teiHeader'",
    )?;
    let mut rows = stmt.query([&files])?;
    while let Some(r) = rows.next()? {
        headers.entry(r.get(0)?).or_default().push((r.get(1)?, r.get(2)?));
    }
    let mut view_units = ViewUnits { units, headers };
    for i in 0..view_units.units.len() {
        let (file, lo) = (view_units.units[i].file, view_units.units[i].lo);
        if view_units.in_header(file, lo) {
            view_units.units[i].holds_header = true;
        }
    }
    Ok(view_units)
}
