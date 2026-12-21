//! Bulk transfer of a view's per-unit operator state — label and order.
//!
//! For a `file_based` view's chunks, whose label and order the
//! operator owns in `chunk_labels` + `chunk_orders`. The file names
//! each chunk by its root's `nodes.durable_id`, not its `root_node_id`.
//!
//! A `root_node_id` is reassigned by the next reload (`DELETE FROM
//! nodes`), so writing it into a file would produce something that
//! silently names different nodes afterwards. `nodes.durable_id` is
//! computed once at load and never recomputed, so a chunk exported by
//! durable id resolves back to whichever row now holds it, and the
//! import resolves the file's identity to the current row.
//!
//! # Format
//!
//! TSV, three columns, one unit per line: `identity`, `order_index`,
//! `label`. `#` starts a comment line and blank lines are skipped. The
//! label is last and takes the rest of the line, so it may contain
//! spaces and tabs; a newline ends the row, so a label cannot hold one.
//! Hand-writable and diffable, which is the point — an operator renames
//! a few hundred chapters in a spreadsheet or an editor.
//!
//! # What is checked
//!
//! Only the schema and identity resolution. A row whose identity does
//! not resolve is reported and skipped; everything that parses is
//! written as given. Nothing validates a label against the config, and
//! `order_index` values are written verbatim — duplicates and gaps
//! included. This is deliberate: the import is a bulk editing tool, and
//! an operator who wants the order renumbered densely edits the
//! `order_index` values and imports them again.

use rusqlite::{params, Connection};

use super::view_config::{resolve_display_unit_kind, DisplayUnitKind};
use super::{IrError, ViewId};

/// One unit's transferable state, on a reload-stable identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitLine {
    /// The chunk root's `nodes.durable_id`.
    pub identity: String,
    pub order_index: i64,
    pub label: String,
}

/// What an import did, for the operator's report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Rows written.
    pub applied: usize,
    /// Rows whose identity resolved to nothing in this view.
    pub unresolved: usize,
}

/// Read every unit of `view_id` as transferable lines, in the
/// operator's order.
///
/// Dispatches on the view's display-unit kind. A `file_based` chunk
/// whose root node carries no `durable_id` is omitted: there would be
/// no stable identity to write, and emitting the volatile
/// `root_node_id` instead is exactly the silent corruption this format
/// exists to avoid.
pub fn dump(conn: &Connection, view_id: ViewId) -> Result<Vec<UnitLine>, IrError> {
    match resolve_display_unit_kind(conn, view_id)? {
        DisplayUnitKind::FileDriven => Err(IrError::InvalidConfig(
            "this view's units come from its driving file, which declares \
             their order and labels; regenerate the driving file to change them"
                .to_string(),
        )),
        DisplayUnitKind::FileBased => {
            let mut stmt = conn.prepare(
                "SELECT n.durable_id, o.order_index, l.label \
                 FROM chunk_orders o \
                 JOIN nodes n ON n.id = o.root_node_id \
                 LEFT JOIN chunk_labels l \
                   ON l.view_id = o.view_id AND l.root_node_id = o.root_node_id \
                 WHERE o.view_id = ?1 AND n.durable_id IS NOT NULL \
                 ORDER BY o.order_index",
            )?;
            let rows = stmt.query_map(params![view_id.0], |r| {
                Ok(UnitLine {
                    identity: r.get(0)?,
                    order_index: r.get(1)?,
                    label: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        }
    }
}

/// Serialise lines to the TSV format, with a header comment naming the
/// identity column for whoever opens the file.
pub fn to_tsv(lines: &[UnitLine]) -> String {
    let mut out = String::from("# durable_id\torder_index\tlabel\n");
    for l in lines {
        out.push_str(&format!("{}\t{}\t{}\n", l.identity, l.order_index, l.label));
    }
    out
}

/// Parse the TSV format.
///
/// Fails on a malformed line rather than skipping it: a line the parser
/// cannot read is a mistake in the file, and silently dropping it would
/// leave the operator believing an edit landed. Unresolvable identities
/// are a different matter — those are a legitimate outcome of a
/// reload, and [`import`] reports them.
pub fn from_tsv(text: &str) -> Result<Vec<UnitLine>, IrError> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(3, '\t');
        let (Some(identity), Some(order), Some(label)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(IrError::UnresolvedConfigRef(format!(
                "line {}: expected 3 tab-separated columns \
                 (identity, order_index, label), got: {line:?}",
                i + 1
            )));
        };
        let order_index = order.trim().parse::<i64>().map_err(|e| {
            IrError::UnresolvedConfigRef(format!(
                "line {}: order_index {:?} is not an integer: {e}",
                i + 1,
                order.trim()
            ))
        })?;
        if identity.trim().is_empty() {
            return Err(IrError::UnresolvedConfigRef(format!("line {}: empty identity", i + 1)));
        }
        out.push(UnitLine {
            identity: identity.trim().to_string(),
            order_index,
            label: label.to_string(),
        });
    }
    Ok(out)
}
