//! The search-string engine: turns a view's IR into search strings.
//!
//! Read-only on the IR. Every element behaviour comes from the
//! [`SearchProfile`](super::search_profile::SearchProfile); the engine
//! knows no element of it (enforced by
//! `tests/search_strings_no_element_names.rs`). The semantics are in
//! `docs/src/datei/search-index.md`.
//!
//! - `ancestors` — the interned ancestor sets of text nodes.
//! - `chars` — character classes and the tokenizer (one per token sequence).
//! - `fold` — a plain text folded into tokens as the search folds a query.
//! - `forms` — the diplomatic, normalized and case-kept normalized forms of a token.
//! - `readings` — enumeration of the readings of a segment under the cap.
//! - `walk` — the IR walk behind [`for_each_search_string`].
//! - `windows` — the window sets of a `file_driven` view's text.

pub use datei_core::ir::search_strings::*;

pub mod walk;
pub mod windows;

use std::collections::HashSet;

pub use ancestors::AncestorSets;
pub use chars::{tokenize, tokenize_normalized, CharClass, CharClasses, Flat, Target};
pub use forms::{diplomatic, normalized, normalized_case_kept, Substitutions};
use rusqlite::{params, Connection, OptionalExtension};
pub use windows::WindowSets;

use super::error::IrError;
use super::search_profile::SearchProfile;
use super::types::{NodeId, SourceFileId, ViewId};
use super::view_files::{self, ViewFileKind};

/// Calls `f` with every search string of `view`, file by file in bind
/// order, holding one file in memory at a time. Ancestor sets are interned
/// into `sets`, and a `file_driven` view's window sets into `window_sets`.
pub fn for_each_search_string(
    conn: &Connection,
    view: ViewId,
    profile: &SearchProfile,
    sets: &mut AncestorSets,
    window_sets: &mut WindowSets,
    mut f: impl FnMut(&SearchString<'_>) -> Result<(), IrError>,
) -> Result<(), IrError> {
    walk::run(conn, view, profile, None, None, sets, window_sets, &mut f).map(|_| ())
}

/// Like [`for_each_search_string`], over the one bound file `file`. Units
/// are the view's; `segment_seq` counts from 0 within the file.
pub fn for_each_search_string_in_file(
    conn: &Connection,
    view: ViewId,
    file: SourceFileId,
    profile: &SearchProfile,
    sets: &mut AncestorSets,
    window_sets: &mut WindowSets,
    mut f: impl FnMut(&SearchString<'_>) -> Result<(), IrError>,
) -> Result<(), IrError> {
    walk::run(conn, view, profile, Some(file), None, sets, window_sets, &mut f).map(|_| ())
}

/// The bound TEI file of `view` whose `source_files.original_path` is
/// `path`; the error names the bound files.
pub fn bound_file(conn: &Connection, view: ViewId, path: &str) -> Result<SourceFileId, IrError> {
    let mut bound = Vec::new();
    for b in view_files::list_bindings(conn, view)? {
        if b.kind != ViewFileKind::Tei {
            continue;
        }
        let original: String = conn.query_row(
            "SELECT original_path FROM source_files WHERE id = ?1",
            [b.source_file_id.0],
            |r| r.get(0),
        )?;
        if original == path {
            return Ok(b.source_file_id);
        }
        bound.push(original);
    }
    let view_name: String = conn.query_row("SELECT name FROM views WHERE id = ?1", [view.0], |r| r.get(0))?;
    Err(IrError::not_found(format!(
        "file '{path}' is not bound to view '{view_name}'; bound files: {}",
        bound.join(", ")
    )))
}

/// The durable id of `node`.
pub fn durable_id(conn: &Connection, node: NodeId) -> Result<Option<String>, IrError> {
    Ok(conn.query_row("SELECT durable_id FROM nodes WHERE id = ?1", [node.0], |r| r.get(0))?)
}

/// The search strings of one file that belong to one of its nodes.
pub enum NodeFilter {
    /// The strings anchored at the node's nearest anchor.
    Anchor(NodeId),
    /// A node in loose text: the strings with a span on a text node of its
    /// subtree.
    Subtree(HashSet<NodeId>),
}

impl NodeFilter {
    /// The filter for the node `durable_id` of `file`, a bound file of
    /// `view`. Its nearest anchor is the anchor in effect where the walk
    /// reaches it under `profile`.
    pub fn new(
        conn: &Connection,
        view: ViewId,
        file: SourceFileId,
        durable_id: &str,
        profile: &SearchProfile,
    ) -> Result<Self, IrError> {
        let found: Option<(i64, i64, i64)> = conn
            .query_row(
                "SELECT id, doc_order, subtree_end FROM nodes \
                 WHERE source_file_id = ?1 AND durable_id = ?2",
                params![file.0, durable_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((id, doc_order, subtree_end)) = found else {
            let path: String =
                conn.query_row("SELECT original_path FROM source_files WHERE id = ?1", [file.0], |r| r.get(0))?;
            return Err(IrError::not_found(format!("node '{durable_id}' not found in '{path}'")));
        };
        let anchor = walk::run(
            conn,
            view,
            profile,
            Some(file),
            Some(NodeId(id)),
            &mut AncestorSets::default(),
            &mut WindowSets::default(),
            &mut |_| Ok(()),
        )?;
        if let Some(anchor) = anchor {
            return Ok(Self::Anchor(anchor));
        }
        let mut stmt = conn.prepare(
            "SELECT id FROM nodes INDEXED BY idx_nodes_source_doc_order \
             WHERE source_file_id = ?1 AND doc_order BETWEEN ?2 AND ?3 AND kind = 'text'",
        )?;
        let texts = stmt
            .query_map(params![file.0, doc_order, subtree_end], |r| r.get(0).map(NodeId))?
            .collect::<Result<HashSet<NodeId>, _>>()?;
        Ok(Self::Subtree(texts))
    }

    pub fn keeps(&self, s: &SearchString<'_>) -> bool {
        match self {
            Self::Anchor(anchor) => s.anchor_node_id == Some(*anchor),
            Self::Subtree(texts) => s
                .tokens
                .iter()
                .flat_map(|t| &t.spans)
                .any(|sp| texts.contains(&sp.text_node_id)),
        }
    }
}
