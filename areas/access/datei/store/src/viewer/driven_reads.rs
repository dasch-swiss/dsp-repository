//! The reads of a file-driven grid's window: each painted node's condition bindings, with the
//! milestones in force, its relation facts and, when a band cell paints an `iiif_image`, the images
//! governing it; and its span. The painting is `datei-web`'s.

use std::collections::HashMap;
use std::sync::Arc;

use crate::ir::driven_grid::DrivenGridDef;
use crate::ir::driven_grid_read::DrivenWindow;
use crate::ir::error::IrError;
use crate::ir::image_query::images_for_nodes;
use crate::ir::query::fetch_attributes_bulk;
use crate::ir::types::{NodeId, SourceFileId};
use crate::processing::dt_condition::{DtNodeBindings, RelationSubject};
use crate::viewer::dt_paint::{bands_paint_images, cell_milestone_kinds, node_bindings};
use crate::viewer::milestone_stamp::MilestoneLookup;
use crate::viewer::relation_facts;
use crate::Reads;

/// A painted node's `(source_file_id, doc_order, subtree_end)`.
pub type NodeSpan = (SourceFileId, i64, i64);

/// Every painted node's condition bindings, fetched in one pass.
///
/// A window is at most a few hundred cells, but a per-node round trip
/// would still be one query each; both halves — the node rows and
/// their attributes — are read in bulk instead. The milestone state of
/// each node is looked up for the kinds the band cells name. Also returns
/// every node's `(source_file_id, doc_order, subtree_end)` span.
pub fn node_bindings_for(
    conn: &impl Reads,
    def: &DrivenGridDef,
    window: &DrivenWindow,
) -> Result<(HashMap<NodeId, DtNodeBindings>, Vec<NodeSpan>), IrError> {
    let conn = crate::handle::conn(conn);
    let node_ids: Vec<NodeId> = window
        .alignments
        .iter()
        .flat_map(|a| a.cells.iter().filter_map(|c| c.node_id))
        .collect();
    if node_ids.is_empty() {
        return Ok((HashMap::new(), Vec::new()));
    }

    // `element_name` and `xml_id` are node-row fields, not attributes.
    let placeholders = std::iter::repeat_n("?", node_ids.len()).collect::<Vec<_>>().join(",");
    let mut stmt = conn.prepare(&format!(
        "SELECT id, element_name, xml_id, source_file_id, doc_order, durable_id, subtree_end \
         FROM nodes \
         WHERE id IN ({placeholders})"
    ))?;
    let params = rusqlite::params_from_iter(node_ids.iter().map(|n| n.0));
    type NodeRow = (String, Option<String>, SourceFileId, i64, Option<String>);
    let mut names: HashMap<NodeId, NodeRow> = HashMap::new();
    let mut spans: Vec<NodeSpan> = Vec::with_capacity(node_ids.len());
    let rows = stmt.query_map(params, |r| {
        Ok((
            NodeId(r.get::<_, i64>(0)?),
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            SourceFileId(r.get::<_, i64>(3)?),
            r.get::<_, i64>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, i64>(6)?,
        ))
    })?;
    for row in rows {
        let (node_id, element_name, xml_id, source_file_id, doc_order, durable_id, subtree_end) = row?;
        spans.push((source_file_id, doc_order, subtree_end));
        names.insert(
            node_id,
            (element_name.unwrap_or_default(), xml_id, source_file_id, doc_order, durable_id),
        );
    }

    let kinds = def.bands.iter().flat_map(|band| {
        band.cells
            .iter()
            .chain(band.default_cell.as_ref())
            .flat_map(|cell| cell_milestone_kinds(&cell.condition, cell.value_json.as_deref()))
    });
    let mut lookup = MilestoneLookup::new(kinds);
    let relation_calls = relation_facts::subject_relation_calls(
        RelationSubject::Node,
        def.bands.iter().flat_map(|band| {
            band.cells
                .iter()
                .chain(band.default_cell.as_ref())
                .map(|cell| cell.condition.as_str())
        }),
    );
    let spellings = relation_facts::resolve_spellings(conn, &relation_calls)?;
    let mut relations = relation_facts::gather(conn, &relation_calls, &spellings, &node_ids)?;
    let attrs_by_node = fetch_attributes_bulk(conn, &node_ids)?;
    let mut images = if bands_paint_images(def) {
        images_for_nodes(conn, &node_ids)?
    } else {
        HashMap::new()
    };
    lookup.cover(names.values().map(|(_, _, file, doc_order, _)| (*file, *doc_order, *doc_order)));
    let mut out = HashMap::with_capacity(names.len());
    for (node_id, (element_name, xml_id, source_file_id, doc_order, durable_id)) in names {
        let mut bindings = node_bindings(element_name, xml_id, durable_id, attrs_by_node.get(&node_id));
        bindings.milestones = lookup.before(conn, source_file_id, doc_order)?;
        bindings.relations = Arc::new(relations.remove(&node_id).unwrap_or_default());
        if let Some(bound) = images.remove(&node_id) {
            bindings.images = bound;
        }
        out.insert(node_id, bindings);
    }
    Ok((out, spans))
}
