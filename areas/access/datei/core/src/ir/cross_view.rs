//! The node a cross-view placement looks up.

use super::types::{NodeId, SourceFileId};

/// A node to place in a view's units: its identity and where it sits in
/// its source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeTarget {
    pub node_id: NodeId,
    pub source_file_id: SourceFileId,
    pub doc_order: i64,
    pub subtree_end: i64,
}
