//! Scope resolution for a DaTEI Table: which `doc_order` ranges of
//! which files a table's rows may match in, at the current reading
//! position.
//!
//! A scope is the intersection of two things:
//!
//! 1. **The table's own reach** — its file set (`file_ids_json`, or every TEI file bound to the
//!    view) narrowed to the subtrees matching its containment path (`TEI > text > body`), or each
//!    file's whole tree when the table has no path.
//! 2. **The reading position** — when `restrict_to_current_chunk` is on, the current chunk's
//!    `route_map` range. Each range is the clamp of the table's span to the chunk, and keeps
//!    `scope_start`, the span's own start in the chunk's file.
//!
//! The chunk's extent is the **route-map range** — the chunk root's
//! `doc_order` through `route_map.doc_order_end` — not the root's
//! `subtree_end`: a milestone-split chunk is rooted at an empty element
//! (`<pb/>`), whose own subtree is a single node while the chunk it
//! opens runs to the next milestone.
//!
//! A file set that excludes the file owning the current chunk yields an
//! empty scope while the chunk restriction is on, so such a table
//! paints nothing at that position.
//!
//! The containment path reuses the split picker's segment shape
//! ([`SplitPathSegment`]): the last segment names the scope-root
//! element and the preceding segments must match its ancestor chain
//! outward, pinning a containment tier without an absolute depth.

use rusqlite::{params, Connection};

use super::error::IrError;
use super::query::lookup_chunk_bounds;
use super::types::{NodeId, SourceFileId, SplitPathSegment, ViewId};

/// One resolved scope range: an inclusive `doc_order` span within one
/// source file. The printer scans element nodes in this span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtScopeRange {
    pub source_file_id: SourceFileId,
    /// Bind order of the file within the view — the printer's event
    /// stream orders by this before `doc_order`, since `doc_order` is
    /// only per-file unique.
    pub sort_index: i32,
    /// Where the table's own containment span starts, before the chunk
    /// clamp: an element starting before `doc_order_start` lies inside the
    /// table's scope iff it starts at or after this.
    pub scope_start: i64,
    pub doc_order_start: i64,
    pub doc_order_end: i64,
}

/// Resolve a table's scope at the current reading position.
///
/// `files` is the table's [`DtFileSelection`](super::dt_file_selection::DtFileSelection)
/// — `All` (every bound TEI file), `None` (no files → paints nothing), or
/// an explicit subset; `containment_path` is its optional scope path; when
/// `restrict_to_current_chunk` is set the result is clamped to the chunk
/// rooted at `chunk_root`.
///
/// Each range is the table's span clamped to the chunk, with `scope_start`
/// the span's start before the clamp.
///
/// Ranges come back ordered by `(sort_index, doc_order_start)`. An
/// empty result means the table paints nothing here.
pub fn resolve_scope(
    conn: &Connection,
    view_id: ViewId,
    chunk_root: Option<NodeId>,
    files: &super::dt_file_selection::DtFileSelection,
    containment_path: Option<&[SplitPathSegment]>,
    restrict_to_current_chunk: bool,
) -> Result<Vec<DtScopeRange>, IrError> {
    use super::dt_file_selection::DtFileSelection;

    // The table's file set ∩ the view's current TEI bindings, in bind
    // order. A file the table names but the view no longer binds is
    // skipped rather than an error — bindings change independently of
    // table definitions.
    let bound: Vec<(SourceFileId, i32)> = super::view_files::list_bindings(conn, view_id)?
        .into_iter()
        .filter(|b| b.kind == super::view_files::ViewFileKind::Tei)
        .map(|b| (b.source_file_id, b.sort_index))
        .collect();
    let mut files: Vec<(SourceFileId, i32)> = match files {
        // `All` tracks the view's current bindings — every bound TEI file.
        DtFileSelection::All => bound,
        // `None` selects no files; the table matches nothing.
        DtFileSelection::None => Vec::new(),
        DtFileSelection::Ids(wanted) => bound.into_iter().filter(|(sf, _)| wanted.contains(sf)).collect(),
    };

    // The chunk restriction clamps to one file — the chunk's own. It
    // needs a chunk to clamp to, and `dt_tables::save_definition`
    // refuses the flag on a view whose units span every file, so the
    // two are set together or not at all.
    let chunk_span = if restrict_to_current_chunk {
        let Some(chunk_root) = chunk_root else {
            return Ok(Vec::new());
        };
        let Some((_root, chunk_doc_end, chunk_sf, chunk_start)) = lookup_chunk_bounds(conn, view_id, chunk_root)?
        else {
            return Ok(Vec::new());
        };
        let chunk_sf = SourceFileId(chunk_sf);
        files.retain(|(sf, _)| *sf == chunk_sf);
        Some((chunk_start, chunk_doc_end))
    } else {
        None
    };

    files.sort_by_key(|(sf, sort_index)| (*sort_index, sf.0));

    let mut out = Vec::new();
    for (sf, sort_index) in files {
        for (start, end) in file_scope_spans(conn, sf, containment_path)? {
            let scope_start = start;
            let (start, end) = match chunk_span {
                None => (start, end),
                Some((chunk_start, chunk_end)) => {
                    let clamped_start = start.max(chunk_start);
                    let clamped_end = end.min(chunk_end);
                    if clamped_start > clamped_end {
                        continue;
                    }
                    (clamped_start, clamped_end)
                }
            };
            out.push(DtScopeRange {
                source_file_id: sf,
                sort_index,
                scope_start,
                doc_order_start: start,
                doc_order_end: end,
            });
        }
    }
    out.sort_by_key(|r| (r.sort_index, r.source_file_id.0, r.doc_order_start));
    Ok(out)
}

/// The `(doc_order, subtree_end)` spans one file contributes: its scope
/// roots' subtrees, or the whole file when the table has no containment
/// path.
fn file_scope_spans(
    conn: &Connection,
    sf: SourceFileId,
    containment_path: Option<&[SplitPathSegment]>,
) -> Result<Vec<(i64, i64)>, IrError> {
    let Some(path) = containment_path.filter(|p| !p.is_empty()) else {
        let span: Option<(i64, i64)> = conn
            .query_row(
                "SELECT doc_order, subtree_end FROM nodes \
                 WHERE source_file_id = ?1 AND parent_id IS NULL",
                params![sf.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        return Ok(span.into_iter().collect());
    };

    let leaf = path.last().expect("non-empty path");
    let ancestors = &path[..path.len() - 1];
    let mut out = Vec::new();
    for node in super::container::matching_nodes(conn, sf, &leaf.name, &leaf.attributes)? {
        if ancestor_chain_matches(conn, node.parent_id, ancestors)? {
            out.push((node.doc_order, node.subtree_end));
        }
    }
    Ok(out)
}

/// Walk up from `parent_id`, confirming the ancestors match `segments`
/// from the node outward. Extra ancestors above the topmost segment are
/// allowed — the path is anchored at the scope root, not at the file
/// root.
fn ancestor_chain_matches(
    conn: &Connection,
    mut parent_id: Option<i64>,
    segments: &[SplitPathSegment],
) -> Result<bool, IrError> {
    for seg in segments.iter().rev() {
        let Some(pid) = parent_id else {
            return Ok(false);
        };
        let row: Option<(String, Option<i64>)> = conn
            .query_row("SELECT element_name, parent_id FROM nodes WHERE id = ?1", params![pid], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
            })
            .ok();
        let Some((name, grandparent)) = row else {
            return Ok(false);
        };
        if name != seg.name || !super::container::node_matches(conn, pid, &seg.attributes)? {
            return Ok(false);
        }
        parent_id = grandparent;
    }
    Ok(true)
}
