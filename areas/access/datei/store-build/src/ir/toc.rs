//! The writes of `ir/toc`; its reads are `datei_store`'s.

pub use datei_store::ir::toc::*;
use roxmltree::{Document, Node};
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use super::error::IrError;

/// Load a TOC declaration, replacing whatever `name` held before.
///
/// Wholesale replace: clears the TOC's rows first, so a reload cannot
/// accumulate. `content_hash` is derived here rather than passed in —
/// the bytes are the input, so nothing else can know it.
///
/// Permissive, never silent: a construct this loader cannot store is
/// recorded in `toc_skip` and the rest of the declaration still loads.
///
/// Loading a [`TocRole::Landing`] TOC removes the landing TOC loaded
/// under another name.
pub fn load(
    conn: &Connection,
    name: &str,
    role: TocRole,
    original_path: &str,
    xml: &str,
) -> Result<LoadReport, IrError> {
    let doc = Document::parse(xml).map_err(|e| IrError::InvalidConfig(format!("TOC XML parse error: {e}")))?;

    let content_hash = {
        let mut h = Sha256::new();
        h.update(xml.as_bytes());
        format!("{:x}", h.finalize())
    };

    if role == TocRole::Landing {
        conn.execute("DELETE FROM toc WHERE role = 'landing' AND name != ?1", params![name])?;
    }
    let toc_id = upsert_toc(conn, name, role, original_path, &content_hash)?;
    clear(conn, toc_id)?;

    let mut entries: Vec<TocRow> = Vec::new();
    let mut skipped: Vec<SkippedEntry> = Vec::new();
    let is_toc = |n: &Node<'_, '_>| n.has_tag_name("list") && n.attribute("type") == Some("toc");
    // The outermost TOC lists: one nested in another is read as part of
    // the branch that holds it.
    for list in doc
        .descendants()
        .filter(|n| is_toc(n) && !n.ancestors().skip(1).any(|a| is_toc(&a)))
    {
        walk(list, 0, ListOf::Toc, &mut entries, &mut skipped);
    }

    let mut stmt = conn.prepare(
        "INSERT INTO toc_entry (toc_id, entry_idx, depth, kind, label, view_name, fragment, grid) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    let mut part_stmt = conn.prepare(
        "INSERT INTO toc_part (toc_id, entry_idx, part_idx, text, view_name, fragment, label) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    let mut leaves = 0;
    // `entry_idx` counts only the entries actually stored, so a skipped
    // `<item>` cannot leave a gap in the dense order the render pages by.
    for (entry_idx, row) in entries.iter().enumerate() {
        let (kind, target) = match &row.kind {
            EntryKind::Branch => ("branch", None),
            EntryKind::Leaf(target) => {
                leaves += 1;
                ("leaf", Some(target))
            }
            EntryKind::Line(_) => ("line", None),
        };
        stmt.execute(params![
            toc_id,
            entry_idx as i64,
            row.depth,
            kind,
            row.label,
            target.and_then(|t| t.view_name.as_deref()),
            target.and_then(|t| t.fragment.as_deref()),
            row.grid
        ])?;
        if let EntryKind::Line(parts) = &row.kind {
            for (part_idx, part) in parts.iter().enumerate() {
                let (text, target, label) = match part {
                    Part::Text(text) => (Some(text.as_str()), None, None),
                    Part::Link { target, label } => (None, Some(target), label.as_deref()),
                };
                part_stmt.execute(params![
                    toc_id,
                    entry_idx as i64,
                    part_idx as i64,
                    text,
                    target.and_then(|t| t.view_name.as_deref()),
                    target.and_then(|t| t.fragment.as_deref()),
                    label
                ])?;
            }
        }
    }
    drop(stmt);
    drop(part_stmt);

    let mut skip_stmt =
        conn.prepare("INSERT INTO toc_skip (toc_id, skip_idx, element, reason) VALUES (?1, ?2, ?3, ?4)")?;
    for (skip_idx, skip) in skipped.iter().enumerate() {
        skip_stmt.execute(params![toc_id, skip_idx as i64, skip.element, skip.reason.as_str()])?;
    }
    drop(skip_stmt);

    Ok(LoadReport { toc_id, entries: entries.len(), leaves, skipped })
}

/// Walk one `<list>`'s items, appending entries in document order.
///
/// A branch's list `<head>` belongs to the branch, which reads it; the
/// walk passes over it. Under a linked entry it is reported as
/// [`SkipReason::HeadUnderLink`], under the top-level list as any other
/// non-item.
fn walk(list: Node<'_, '_>, depth: i64, owner: ListOf, entries: &mut Vec<TocRow>, skipped: &mut Vec<SkippedEntry>) {
    for child in list.children().filter(|n| n.is_element()) {
        if child.has_tag_name("head") {
            match owner {
                ListOf::Branch => continue,
                ListOf::Entry => {
                    skip(skipped, child, SkipReason::HeadUnderLink);
                    continue;
                }
                ListOf::Toc => {}
            }
        }
        if !child.has_tag_name("item") {
            skip(skipped, child, SkipReason::UnexpectedChild);
            continue;
        }
        let sublist = child.children().find(|n| n.is_element() && n.has_tag_name("list"));
        let grid = sublist.is_some_and(|list| {
            list.attribute("rend")
                .is_some_and(|rend| rend.split_whitespace().any(|w| w == "grid"))
        });
        let has_link = child
            .children()
            .any(|n| n.is_element() && n.has_tag_name("ref") && n.attribute("target").and_then(parse_target).is_some());
        let row = if let Some(corresp) = child.attribute("corresp") {
            // A leaf: `@corresp` names its target; its text is its own
            // label.
            match parse_target(corresp) {
                Some(target) => TocRow {
                    depth,
                    label: label_of(child, skipped),
                    kind: EntryKind::Leaf(target),
                    grid,
                },
                None => {
                    // Its children load in its place.
                    skip(skipped, child, SkipReason::Empty);
                    if let Some(sublist) = sublist {
                        walk(sublist, depth, ListOf::Entry, entries, skipped);
                    }
                    continue;
                }
            }
        } else if let (Some(sublist), false) = (sublist, has_link) {
            // A branch: no target, but a list of children under a
            // heading — the list's `<head>`, else the item's own text.
            for other in child.children().filter(|n| n.is_element() && *n != sublist) {
                skip(skipped, other, SkipReason::UnexpectedChild);
            }
            let head = sublist.children().find(|n| n.is_element() && n.has_tag_name("head"));
            let label = match head {
                Some(head) => label_of(head, skipped),
                None => label_of(child, skipped),
            };
            let Some(label) = label else {
                skip(skipped, child, SkipReason::NoHeading);
                continue;
            };
            entries.push(TocRow { depth, label: Some(label), kind: EntryKind::Branch, grid });
            walk(sublist, depth + 1, ListOf::Branch, entries, skipped);
            continue;
        } else {
            // A line when it holds a link; otherwise nothing to navigate
            // to and nothing to group.
            let parts = line_parts(child, skipped);
            if !parts.iter().any(|p| matches!(p, Part::Link { .. })) {
                skip(skipped, child, SkipReason::Empty);
                if let Some(sublist) = sublist {
                    walk(sublist, depth, ListOf::Entry, entries, skipped);
                }
                continue;
            }
            TocRow { depth, label: None, kind: EntryKind::Line(parts), grid }
        };
        entries.push(row);
        if let Some(sublist) = sublist {
            walk(sublist, depth + 1, ListOf::Entry, entries, skipped);
        }
    }
}

/// A line's text and `<ref target>` links, in document order, each
/// text whitespace-collapsed. Any other element is reported and its text
/// not read; a `<ref>` without a target is reported as `Empty`.
fn line_parts(item: Node<'_, '_>, skipped: &mut Vec<SkippedEntry>) -> Vec<Part> {
    let mut parts = Vec::new();
    for child in item.children() {
        if child.is_text() {
            let text = collapse(child.text().unwrap_or(""));
            if !text.is_empty() {
                parts.push(Part::Text(text));
            }
        } else if child.is_element() && child.has_tag_name("ref") {
            match child.attribute("target").and_then(parse_target) {
                Some(target) => parts.push(Part::Link { target, label: label_of(child, skipped) }),
                None => skip(skipped, child, SkipReason::Empty),
            }
        } else if child.is_element() && !child.has_tag_name("list") {
            skip(skipped, child, SkipReason::MarkupInLabel);
        }
    }
    parts
}

/// A label's plain text — the element's own text nodes, whitespace
/// collapsed — or `None` when there is none. An element inside it, other
/// than a branch's list, is reported and not read.
fn label_of(node: Node<'_, '_>, skipped: &mut Vec<SkippedEntry>) -> Option<String> {
    let mut text = String::new();
    for child in node.children() {
        if child.is_text() {
            text.push_str(child.text().unwrap_or(""));
            text.push(' ');
        } else if child.is_element() && !child.has_tag_name("list") {
            skip(skipped, child, SkipReason::MarkupInLabel);
        }
    }
    let text = collapse(&text);
    (!text.is_empty()).then_some(text)
}

/// The TOC's row id, inserting it or updating what it points at.
fn upsert_toc(
    conn: &Connection,
    name: &str,
    role: TocRole,
    original_path: &str,
    content_hash: &str,
) -> Result<i64, IrError> {
    conn.execute(
        "INSERT INTO toc (name, original_path, content_hash, role) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(name) DO UPDATE SET original_path = ?2, content_hash = ?3, role = ?4",
        params![name, original_path, content_hash, role.as_str()],
    )?;
    Ok(conn.query_row("SELECT id FROM toc WHERE name = ?1", params![name], |r| r.get(0))?)
}

/// Drop a TOC's entries, parts and skips, keeping the `toc` row itself.
///
/// `toc_entry`, `toc_part` and `toc_skip` CASCADE off `toc`, so deleting
/// the row would clear them — but a reload keeps the TOC and must clear
/// them itself.
fn clear(conn: &Connection, toc_id: i64) -> Result<(), IrError> {
    conn.execute("DELETE FROM toc_entry WHERE toc_id = ?1", params![toc_id])?;
    conn.execute("DELETE FROM toc_part WHERE toc_id = ?1", params![toc_id])?;
    conn.execute("DELETE FROM toc_skip WHERE toc_id = ?1", params![toc_id])?;
    Ok(())
}
