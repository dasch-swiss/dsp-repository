//! The writes of `ir/resolve`; its reads are `datei_store`'s.

use std::collections::HashMap;

pub use datei_store::ir::resolve::*;
use rusqlite::{params, Connection};

use super::cancel::Cancel;
use super::error::IrError;
use super::types::{PointerConfig, ResolveStats, SourceFileId};
use super::IrDb;

/// In-conn variant of [`IrDb::rebuild_after_pointer_config_change`]
/// for use inside an already-open lifecycle transaction (where
/// opening a nested `Connection::transaction()` would fail). Reads
/// the active pointer-config and runs the same
/// `repopulate_pending_pointers + resolve_in_conn` pipeline directly
/// on the caller's connection.
pub fn rebuild_after_pointer_config_change_in_conn(conn: &Connection) -> Result<ResolveStats, IrError> {
    rebuild_after_pointer_config_change_with(conn, Cancel::NEVER)
}

/// [`rebuild_after_pointer_config_change_in_conn`], asking `cancel` between rows.
pub fn rebuild_after_pointer_config_change_with(
    conn: &Connection,
    cancel: Cancel<'_>,
) -> Result<ResolveStats, IrError> {
    let cfg = crate::ir::IrDb::get_pointer_config_in_conn(conn)?;
    repopulate_pending_pointers(conn, &cfg, cancel)?;
    let stats = resolve_in_conn(conn, None, cancel)?;
    Ok(stats)
}

fn repopulate_pending_pointers(tx: &Connection, cfg: &PointerConfig, cancel: Cancel<'_>) -> Result<(), IrError> {
    tx.execute("DELETE FROM ref_edges", [])?;
    tx.execute("DELETE FROM pending_pointers", [])?;

    if matches!(cfg, PointerConfig::None) {
        return Ok(());
    }

    // (node_id, attr_name, value, element_name, source_file_id).
    let rows: Vec<(i64, String, String, String, i64)> = {
        let mut stmt = tx.prepare(
            "SELECT a.node_id, a.name, a.value, n.element_name, n.source_file_id \
             FROM attributes a JOIN nodes n ON a.node_id = n.id \
             WHERE n.element_name IS NOT NULL",
        )?;
        let r = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        r.collect::<Result<Vec<_>, _>>()?
    };

    let mut insert_pending = tx.prepare_cached(
        "INSERT INTO pending_pointers(source_node_id, source_file_id, attr_name, position, raw_token) \
         VALUES(?1, ?2, ?3, ?4, ?5)",
    )?;

    for (n, (node_id, attr_name, value, element_name, source_file_id)) in rows.into_iter().enumerate() {
        cancel.check_row(n)?;
        if !cfg.matches(&attr_name, &element_name) {
            continue;
        }
        for (position, token) in (0_i64..).zip(value.split_whitespace()) {
            insert_pending.execute(params![node_id, source_file_id, attr_name, position, token,])?;
        }
    }

    Ok(())
}

pub fn resolve_in_conn(
    tx: &Connection,
    only_source_files: Option<&[i64]>,
    cancel: Cancel<'_>,
) -> Result<ResolveStats, IrError> {
    // Build path -> SourceMeta once for cross-file lookups.
    let mut paths: HashMap<String, SourceMeta> = HashMap::new();
    {
        let mut stmt = tx.prepare("SELECT id, original_path, registered FROM source_files")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)? != 0))
        })?;
        for row in rows {
            let (id, path, registered) = row?;
            paths.insert(path, SourceMeta { id, registered });
        }
    }

    let mut prefix_cache = PrefixCache::new(tx);
    let registers = super::registers::Registers::load(tx)?.file_ids().to_vec();

    // Pull every pending_pointers row into memory. Even on a 155k-element
    // file the pending_pointers table is bounded by attribute count, and
    // for typical pointer configs it's well under 100k rows. Streaming
    // would force us to release the SELECT statement before INSERTing,
    // which complicates the borrow checker without a measurable win.
    let pendings: Vec<(i64, i64, String, i64, String)> = {
        let mut stmt = match only_source_files {
            None => tx.prepare(
                "SELECT source_node_id, source_file_id, attr_name, position, raw_token \
                 FROM pending_pointers",
            )?,
            Some(_) => tx.prepare(
                "SELECT source_node_id, source_file_id, attr_name, position, raw_token \
                 FROM pending_pointers WHERE source_file_id = ?1",
            )?,
        };
        let row_iter = |r: &rusqlite::Row<'_>| {
            Ok::<_, rusqlite::Error>((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
            ))
        };
        match only_source_files {
            None => stmt.query_map([], row_iter)?.collect::<Result<Vec<_>, _>>()?,
            Some(ids) => {
                // Multiple SELECTs (one per source_file_id) keeps the
                // statement reusable and avoids dynamic IN-list SQL.
                let mut acc = Vec::new();
                for id in ids {
                    let r = stmt.query_map(params![id], row_iter)?;
                    for row in r {
                        acc.push(row?);
                    }
                }
                acc
            }
        }
    };

    let mut stats = ResolveStats::default();

    // ref_edges now carries the two-stage diagnostic
    // fields (resolved_by, alternate_target_node_id, raw_target) on
    // every row. The same-file branch (`#frag`) and unresolved rows
    // leave resolved_by + alternate_target_node_id NULL.
    let mut insert_edge = tx.prepare_cached(
        "INSERT INTO ref_edges(source_node_id, attr_name, position, target_node_id, \
         target_external_path, target_unresolved, unresolved_reason, \
         resolved_by, alternate_target_node_id, raw_target) \
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;

    for (n, (source_node_id, source_file_id, attr_name, position, raw_token)) in pendings.iter().enumerate() {
        cancel.check_row(n)?;
        let classification = classify_token(tx, *source_file_id, raw_token, &paths, &registers, &mut prefix_cache)?;

        match classification {
            Classification::Resolved {
                target_node_id,
                resolved_by,
                alternate_target_node_id,
                raw_target,
            } => {
                insert_edge.execute(params![
                    source_node_id,
                    attr_name,
                    position,
                    target_node_id,
                    Option::<String>::None, // target_external_path
                    0i64,                   // target_unresolved
                    Option::<String>::None, // unresolved_reason
                    resolved_by,
                    alternate_target_node_id,
                    raw_target,
                ])?;
                stats.resolved += 1;
                if resolved_by == Some("register") {
                    stats.resolved_register += 1;
                }
            }
            Classification::Unresolved { reason, external, raw_target } => {
                insert_edge.execute(params![
                    source_node_id,
                    attr_name,
                    position,
                    Option::<i64>::None, // target_node_id
                    external,
                    1i64, // target_unresolved
                    reason,
                    Option::<&'static str>::None, // resolved_by
                    Option::<i64>::None,          // alternate_target_node_id
                    raw_target,
                ])?;
                stats.unresolved += 1;
                match reason {
                    "no_xml_id" => stats.unresolved_no_xml_id += 1,
                    "unregistered_path" => stats.unresolved_unregistered_path += 1,
                    "deregistered" => stats.unresolved_deregistered += 1,
                    "unknown_prefix" => stats.unresolved_unknown_prefix += 1,
                    "prefix_no_match" => stats.unresolved_prefix_no_match += 1,
                    "ambiguous_register" => stats.unresolved_ambiguous_register += 1,
                    _ => {}
                }
            }
            Classification::External { url } => {
                // External link: recorded, but not resolved and not
                // unresolved. `target_unresolved = 0` keeps it out of
                // `list_unresolved_refs_for_view`'s rows; `target_node_id` stays NULL so the
                // slot-render queries (which require a target node) skip it.
                insert_edge.execute(params![
                    source_node_id,
                    attr_name,
                    position,
                    Option::<i64>::None,          // target_node_id
                    url,                          // target_external_path
                    0i64,                         // target_unresolved
                    Option::<&'static str>::None, // unresolved_reason
                    Option::<&'static str>::None, // resolved_by
                    Option::<i64>::None,          // alternate_target_node_id
                    Option::<String>::None,       // raw_target
                ])?;
                stats.external += 1;
            }
        }
    }

    drop(insert_edge);

    // Drain pending_pointers (scoped or all).
    match only_source_files {
        None => {
            tx.execute("DELETE FROM pending_pointers", [])?;
        }
        Some(ids) => {
            for id in ids {
                tx.execute("DELETE FROM pending_pointers WHERE source_file_id = ?1", params![id])?;
            }
        }
    }

    Ok(stats)
}

/// The writes of this module over [`IrDb`].
pub trait IrDbResolve {
    /// Drain every `pending_pointers` row, classify the token, write a
    /// `ref_edges` row, then `DELETE FROM pending_pointers`. One TX.
    ///
    /// `pending_pointers` is the source of truth (populated either by
    /// load or by `rebuild_after_pointer_config_change`). The
    /// `attributes` and `nodes` tables are not touched.
    fn resolve_references(&mut self) -> Result<ResolveStats, IrError>;

    /// Resolve only the pending pointers that originate from
    /// `source_file_id IN sfs`. Used by callers that want a per-file
    /// scoped resolve without touching other files' edges.
    fn resolve_references_for_files(&mut self, sfs: &[SourceFileId]) -> Result<ResolveStats, IrError>;

    /// pointer-config flip rebuild. The `attributes` table
    /// is the source of truth; XML is never re-parsed. One TX.
    ///
    /// Steps:
    /// 1. Delete every `ref_edges` and `pending_pointers` row.
    /// 2. Walk `attributes JOIN nodes`. For each `(node_id, attr_name, value, element_name,
    ///    source_file_id)` where the new `PointerConfig` matches, tokenise on whitespace and insert
    ///    one `pending_pointers` row per non-empty token (positions 0..n).
    /// 3. Run `resolve_in_conn` to produce fresh `ref_edges`.
    fn rebuild_after_pointer_config_change(&mut self) -> Result<ResolveStats, IrError>;
}

impl IrDbResolve for IrDb {
    /// Drain every `pending_pointers` row, classify the token, write a
    /// `ref_edges` row, then `DELETE FROM pending_pointers`. One TX.
    ///
    /// `pending_pointers` is the source of truth (populated either by
    /// load or by `rebuild_after_pointer_config_change`). The
    /// `attributes` and `nodes` tables are not touched.
    fn resolve_references(&mut self) -> Result<ResolveStats, IrError> {
        let conn = self.conn_mut();
        let tx = conn.transaction()?;
        let stats = resolve_in_conn(&tx, None, Cancel::NEVER)?;
        tx.commit()?;
        Ok(stats)
    }

    /// Resolve only the pending pointers that originate from
    /// `source_file_id IN sfs`. Used by callers that want a per-file
    /// scoped resolve without touching other files' edges.
    fn resolve_references_for_files(&mut self, sfs: &[SourceFileId]) -> Result<ResolveStats, IrError> {
        if sfs.is_empty() {
            return Ok(ResolveStats::default());
        }
        let conn = self.conn_mut();
        let tx = conn.transaction()?;
        let ids: Vec<i64> = sfs.iter().map(|s| s.0).collect();
        let stats = resolve_in_conn(&tx, Some(&ids), Cancel::NEVER)?;
        tx.commit()?;
        Ok(stats)
    }

    /// pointer-config flip rebuild. The `attributes` table
    /// is the source of truth; XML is never re-parsed. One TX.
    ///
    /// Steps:
    /// 1. Delete every `ref_edges` and `pending_pointers` row.
    /// 2. Walk `attributes JOIN nodes`. For each `(node_id, attr_name, value, element_name,
    ///    source_file_id)` where the new `PointerConfig` matches, tokenise on whitespace and insert
    ///    one `pending_pointers` row per non-empty token (positions 0..n).
    /// 3. Run `resolve_in_conn` to produce fresh `ref_edges`.
    fn rebuild_after_pointer_config_change(&mut self) -> Result<ResolveStats, IrError> {
        let cfg = self.get_pointer_config()?;
        let conn = self.conn_mut();
        let tx = conn.transaction()?;
        repopulate_pending_pointers(&tx, &cfg, Cancel::NEVER)?;
        let stats = resolve_in_conn(&tx, None, Cancel::NEVER)?;
        tx.commit()?;
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_join_basic() {
        assert_eq!(
            compute_relative_to_source("letters/letter-001.xml", "refs/people.xml"),
            Some("letters/refs/people.xml".to_string())
        );
    }

    #[test]
    fn rel_join_dot_dot() {
        assert_eq!(
            compute_relative_to_source("letters/letter-001.xml", "../shared/notes.xml"),
            Some("shared/notes.xml".to_string())
        );
    }

    #[test]
    fn rel_join_dot_self() {
        assert_eq!(
            compute_relative_to_source("letters/letter-001.xml", "./sibling.xml"),
            Some("letters/sibling.xml".to_string())
        );
    }

    #[test]
    fn rel_join_escape_root_returns_none() {
        assert_eq!(compute_relative_to_source("letters/letter-001.xml", "../../escape.xml"), None);
    }

    #[test]
    fn rel_join_from_root_level_file() {
        // source at root → parent dir is empty → ".." escapes.
        assert_eq!(compute_relative_to_source("intro.xml", "../escape.xml"), None);
        // sibling at root works.
        assert_eq!(
            compute_relative_to_source("intro.xml", "people.xml"),
            Some("people.xml".to_string())
        );
    }

    #[test]
    fn rel_join_backslashes_normalised() {
        assert_eq!(
            compute_relative_to_source("letters\\letter-001.xml", "refs\\people.xml"),
            Some("letters/refs/people.xml".to_string())
        );
    }

    #[test]
    fn root_normalize_plain() {
        assert_eq!(normalize_root_relative("refs/people.xml"), Some("refs/people.xml".to_string()));
    }

    #[test]
    fn root_normalize_leading_dot_slash() {
        assert_eq!(
            normalize_root_relative("./refs/people.xml"),
            Some("refs/people.xml".to_string())
        );
    }

    #[test]
    fn root_normalize_inner_dot() {
        assert_eq!(
            normalize_root_relative("refs/./people.xml"),
            Some("refs/people.xml".to_string())
        );
    }

    #[test]
    fn root_normalize_dot_dot_rejected() {
        assert_eq!(normalize_root_relative("../escape.xml"), None);
    }

    #[test]
    fn root_normalize_backslashes() {
        assert_eq!(normalize_root_relative("refs\\people.xml"), Some("refs/people.xml".to_string()));
    }
}
