//! The reads of the chunk renderer the DaTEI Table painting shares: the range a node renders
//! within a unit, with the chain of elements reopened around it.

use crate::ir::error::IrError;
use crate::ir::query::{ancestor_chain, fetch_node, RenderNode};
use crate::ir::types::NodeId;

/// The ancestor chain a unit reopens around its range, outermost first.
///
/// With `top = None` the chain is every ancestor of `node`; with
/// `top = Some(t)` it starts at `t` (an ancestor of `node`) and everything
/// above `t` is dropped, so a slot's scope does not leak out of its cell.
/// Empty for a node at the file root.
///
/// See docs/architecture/viewer.md "The render contract" (DOM
/// equivalence) — a unit renders inside its reopened ancestor chain so
/// descendant CSS selectors continue to apply.
///
/// Errors if `top` is not on the ancestor path of `node`.
pub fn reopened_chain(conn: &impl crate::Reads, node: NodeId, top: Option<NodeId>) -> Result<Vec<RenderNode>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut ancestors = ancestor_chain(conn, node)?;
    if let Some(top) = top {
        let start = ancestors
            .iter()
            .position(|a| a.id == top)
            .ok_or_else(|| IrError::InvalidConfig(format!("chain top {} not an ancestor of {}", top.0, node.0)))?;
        ancestors.drain(..start);
    }
    Ok(ancestors)
}

/// How [`unit_range`] reopens the ancestor chain around its range.
#[derive(Clone, Copy)]
pub enum Reopen {
    /// No chain.
    None,
    /// The chain runs from the scope down; empty when the scope lies inside
    /// the chunk.
    FromScope,
    /// The chain runs from the scope down when the scope straddles the
    /// chunk's start, and is the scope's own ancestors when the scope lies
    /// inside the chunk.
    AboveScope,
}

/// The range a scope node renders within a chunk, with its reopened chain.
pub struct UnitRange {
    pub chain: Vec<RenderNode>,
    pub range_start: NodeId,
    pub range_end: i64,
}

/// The intersection of `scope`'s subtree with the chunk rooted at
/// `chunk_root` and ending at `chunk_end` (a `doc_order`), and the chain
/// reopened around it. `scope` and `chunk_root` lie in one file.
///
/// - `scope` encloses `chunk_root` strictly: the range is `[chunk_root, min(scope.subtree_end,
///   chunk_end)]`; the chain is the path from `scope` down to `chunk_root`'s parent for
///   [`Reopen::FromScope`] and [`Reopen::AboveScope`], empty for [`Reopen::None`].
/// - `scope` is `chunk_root` or lies below it: the range is `[scope, min(scope.subtree_end,
///   chunk_end)]`; the chain is `scope`'s own ancestors for [`Reopen::AboveScope`], empty
///   otherwise.
///
/// The scope and the chunk root lie on one ancestor line (the tree is
/// laminar), so the range starts at the later-starting of the two and
/// `max(starts) > min(ends)` is a complete disjointness test.
///
/// `None` when the scope and the chunk are disjoint.
pub fn unit_range(
    conn: &impl crate::Reads,
    chunk_root: NodeId,
    chunk_end: i64,
    scope: NodeId,
    reopen: Reopen,
) -> Result<Option<UnitRange>, IrError> {
    let conn = crate::handle::conn(conn);
    let scope_node = fetch_node(conn, scope)?;
    let chunk_root_doc_order = fetch_node(conn, chunk_root)?.doc_order;
    let range_end = scope_node.subtree_end.min(chunk_end);
    if scope_node.doc_order.max(chunk_root_doc_order) > range_end {
        return Ok(None);
    }
    let (range_start, chain) = if scope_node.doc_order < chunk_root_doc_order {
        let chain = match reopen {
            Reopen::None => Vec::new(),
            Reopen::FromScope | Reopen::AboveScope => reopened_chain(conn, chunk_root, Some(scope))?,
        };
        (chunk_root, chain)
    } else {
        let chain = match reopen {
            Reopen::AboveScope => reopened_chain(conn, scope, None)?,
            Reopen::None | Reopen::FromScope => Vec::new(),
        };
        (scope, chain)
    };
    Ok(Some(UnitRange { chain, range_start, range_end }))
}
