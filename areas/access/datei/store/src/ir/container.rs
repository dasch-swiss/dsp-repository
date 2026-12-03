//! The container definition — one element plus attribute predicates on
//! the node itself — and the node matcher it is resolved with.
//!
//! The definition is display-unit configuration in `view_config` under
//! `container.*`. The matcher reads `@xml:id` from the native
//! `nodes.xml_id` column and every other attribute from `attributes`,
//! one attribute query per file.

use std::collections::HashMap;

pub use datei_core::ir::container::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::types::{SlotPickerAttribute, SourceFileId, ViewId};

/// Read the container definition from `view_config`, or `None` when
/// the view has no container element configured.
///
/// An absent element means no container is configured yet — a view
/// between creation and its first container save — and yields no
/// units rather than an error.
pub fn resolve_container_def(conn: &Connection, view_id: ViewId) -> Result<Option<ContainerDef>, IrError> {
    use super::view_config::{get, ViewConfigKey};

    let element: Option<String> = get(conn, view_id, &ViewConfigKey::ContainerElement)?;
    let Some(element) = element.filter(|e| !e.is_empty()) else {
        return Ok(None);
    };
    let filter_json: Option<String> = get(conn, view_id, &ViewConfigKey::ContainerFilterJson)?;

    Ok(Some(ContainerDef {
        element,
        filter: parse_json_or_default(filter_json.as_deref()),
    }))
}

/// The attribute rows of one file's `element` occurrences, keyed by
/// node — one query per file instead of one per node and predicate
/// (the batched-reader guardrail).
fn attrs_for_element(
    conn: &Connection,
    sf: SourceFileId,
    element: &str,
) -> Result<HashMap<i64, HashMap<String, String>>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT a.node_id, a.name, a.value FROM attributes a \
             JOIN nodes n ON n.id = a.node_id \
         WHERE n.source_file_id = ?1 AND n.element_name = ?2 AND n.kind = 'element'",
    )?;
    let rows: Vec<(i64, String, String)> = stmt
        .query_map(params![sf.0, element], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut out: HashMap<i64, HashMap<String, String>> = HashMap::new();
    for (node_id, name, value) in rows {
        out.entry(node_id).or_default().insert(name, value);
    }
    Ok(out)
}

/// `true` iff one node satisfies every predicate: the per-node check
/// for a containment path's ancestor steps and for candidates that
/// arrive one at a time. Same semantics as [`matches_filter`].
pub(crate) fn node_matches(
    conn: &Connection,
    node_id: i64,
    predicates: &[SlotPickerAttribute],
) -> Result<bool, IrError> {
    if predicates.is_empty() {
        return Ok(true);
    }
    let xml_id: Option<String> = if predicates.iter().any(|p| p.attr == "xml:id") {
        conn.query_row("SELECT xml_id FROM nodes WHERE id = ?1", params![node_id], |r| r.get(0))?
    } else {
        None
    };
    let attrs: HashMap<String, String> = if needs_attr_rows(predicates) {
        let mut stmt = conn.prepare_cached("SELECT name, value FROM attributes WHERE node_id = ?1")?;
        let rows = stmt.query_map(params![node_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    } else {
        HashMap::new()
    };
    Ok(matches_filter(xml_id.as_deref(), Some(&attrs), predicates))
}

/// Every `element` node of one file satisfying every predicate, at any
/// depth, in document order: one candidate query and at most one
/// attribute query for the file.
pub(crate) fn matching_nodes(
    conn: &Connection,
    sf: SourceFileId,
    element: &str,
    predicates: &[SlotPickerAttribute],
) -> Result<Vec<MatchedNode>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT id, xml_id, doc_order, subtree_end, parent_id FROM nodes \
             WHERE source_file_id = ?1 AND element_name = ?2 AND kind = 'element' \
         ORDER BY doc_order",
    )?;
    let candidates: Vec<(Option<String>, MatchedNode)> = stmt
        .query_map(params![sf.0, element], |r| {
            Ok((
                r.get(1)?,
                MatchedNode {
                    id: r.get(0)?,
                    doc_order: r.get(2)?,
                    subtree_end: r.get(3)?,
                    parent_id: r.get(4)?,
                },
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let attrs = if needs_attr_rows(predicates) {
        attrs_for_element(conn, sf, element)?
    } else {
        HashMap::new()
    };
    Ok(candidates
        .into_iter()
        .filter(|(xml_id, n)| matches_filter(xml_id.as_deref(), attrs.get(&n.id), predicates))
        .map(|(_, n)| n)
        .collect())
}
