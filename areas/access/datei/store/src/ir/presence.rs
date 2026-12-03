//! Leaf presence: which nodes of a source file have content inside a range.
//!
//! `nodes.doc_order` is one dense pre-order counter per source file over
//! elements and text runs; `subtree_end` is the `doc_order` of a node's
//! last descendant. A **leaf** is a node with no descendants, i.e.
//! `subtree_end == doc_order`: every text run and every empty element.
//!
//! A node is **present** in a range `[a, b]` of its file iff a leaf lies in
//! `[max(doc_order, a), min(subtree_end, b)]`. Because `doc_order` is
//! pre-order, a node's first leaf is the first leaf at or after the node's
//! own `doc_order`, and it always lies inside the node's subtree.
//!
//! Placing a node in a unit of a split view goes by its leaves, never by
//! its start tag alone.
//!
//! [`first_leaves`] and [`presence_mask`] decide presence in Rust;
//! [`present_in_range_sql`] is its SQL form.

use std::collections::HashMap;

use rusqlite::Connection;

use super::error::IrError;
use super::query::RenderNode;
use super::types::{NodeId, SourceFileId};

/// Pinned to `idx_nodes_source_doc_order`; no `kind` filter, which would
/// defeat that index.
pub const FIRST_LEAVES_SQL: &str = "\
    SELECT t.value ->> 0, \
           (SELECT d.doc_order FROM nodes d INDEXED BY idx_nodes_source_doc_order \
             WHERE d.source_file_id = t.value ->> 1 AND d.doc_order >= t.value ->> 2 \
               AND d.subtree_end = d.doc_order \
             ORDER BY d.doc_order LIMIT 1) \
    FROM json_each(?1) t";

/// SQL `EXISTS (...)` fragment: node `alias` is present in the range
/// `[lo, hi]` of its source file, i.e. a leaf lies in
/// `[max(alias.doc_order, lo), min(alias.subtree_end, hi)]`.
///
/// `lo` and `hi` are SQL expressions or placeholders spliced verbatim.
/// Pinned to `idx_nodes_source_doc_order`; never add a `kind` filter, which
/// defeats that index.
pub fn present_in_range_sql(alias: &str, lo: &str, hi: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM nodes l INDEXED BY idx_nodes_source_doc_order \
         WHERE l.source_file_id = {alias}.source_file_id \
           AND l.doc_order BETWEEN max({alias}.doc_order, {lo}) \
                               AND min({alias}.subtree_end, {hi}) \
           AND l.subtree_end = l.doc_order)"
    )
}

/// For each `(node id, source file, doc_order)` target, the `doc_order` of
/// the first leaf at or after it in that file, in one query.
///
/// A target with no leaf at or after it is absent from the result.
pub fn first_leaves(
    conn: &Connection,
    targets: &[(NodeId, SourceFileId, i64)],
) -> Result<HashMap<NodeId, i64>, IrError> {
    let mut out = HashMap::with_capacity(targets.len());
    let triples: Vec<[i64; 3]> = targets
        .iter()
        .map(|(node, file, doc_order)| [node.0, file.0, *doc_order])
        .collect();
    let json = serde_json::to_string(&triples)?;
    let mut stmt = conn.prepare_cached(FIRST_LEAVES_SQL)?;
    let mut rows = stmt.query([json])?;
    while let Some(r) = rows.next()? {
        if let Some(leaf) = r.get::<_, Option<i64>>(1)? {
            out.insert(NodeId(r.get(0)?), leaf);
        }
    }
    Ok(out)
}

/// Which of `nodes` are present in the range they make up: a leaf is
/// present, an element is present iff the first leaf at or after it lies
/// inside its subtree. Leaves after the range are not in `nodes`, so an
/// element whose content all lies after the range is absent.
///
/// Precondition: `nodes` is the range's rows of one file, sorted by
/// `doc_order`, starting at the range start.
pub fn presence_mask(nodes: &[RenderNode]) -> Vec<bool> {
    let mut mask = vec![false; nodes.len()];
    let mut next_leaf: Option<i64> = None;
    for (i, n) in nodes.iter().enumerate().rev() {
        if n.subtree_end == n.doc_order {
            next_leaf = Some(n.doc_order);
            mask[i] = true;
        } else {
            mask[i] = next_leaf.is_some_and(|leaf| leaf <= n.subtree_end);
        }
    }
    mask
}
