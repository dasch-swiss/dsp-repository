//! The writes of `ir/driving_file`; its reads are `datei_store`'s.

pub use datei_store::ir::driving_file::*;
use roxmltree::Document;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use super::error::IrError;
use super::types::ViewId;

/// Load a driving file's `<listWit>` witnesses, `<linkGrp>` windows,
/// their `@domains` columns, and their `<link>` rows/cells into the
/// view's `driven_*` tables, then resolve every cell's `pointer_text`
/// against the current `nodes` snapshot ([`super::driving_file_resolve::resolve`]) —
/// a fresh load returns with `node_id` / `unresolved_reason` already
/// filled in, not NULL-NULL waiting for a separate call.
///
/// Wholesale replace: calls [`clear`] first, so a re-load (e.g. the
/// same `original_path` re-uploaded) leaves no stale rows behind.
///
/// Rejects a `<link>` whose `@target` entry count does not match its
/// `<linkGrp>`'s `@domains` entry count — the format's one contract.
/// The whole load is one transaction: an arity mismatch anywhere in
/// the file aborts the load with nothing written, rather than leaving
/// a partially loaded registry an operator could mistake for complete.
pub fn load(conn: &Connection, view_id: ViewId, original_path: &str, xml: &str) -> Result<LoadReport, IrError> {
    let doc = Document::parse(xml).map_err(|e| IrError::InvalidConfig(format!("driving file XML parse error: {e}")))?;

    let content_hash = {
        let mut h = Sha256::new();
        h.update(xml.as_bytes());
        format!("{:x}", h.finalize())
    };

    // What this load is about to replace, read before `clear` takes
    // it away. Counting the outgoing grid here is the only moment it
    // exists to be counted.
    let previous = get_registry(conn, view_id)?.map(|row| -> Result<_, IrError> {
        let count = |sql: &str| -> Result<i64, IrError> { Ok(conn.query_row(sql, params![view_id.0], |r| r.get(0))?) };
        Ok((
            row.content_hash,
            row.loaded_at,
            count("SELECT COUNT(*) FROM driven_window WHERE view_id = ?1")?,
            count("SELECT COUNT(DISTINCT col_id) FROM driven_column WHERE view_id = ?1")?,
            count(
                "SELECT COUNT(DISTINCT window_id || '\u{1}' || alignment_id) \
                   FROM driven_cell WHERE view_id = ?1",
            )?,
            count("SELECT COUNT(*) FROM driven_cell WHERE view_id = ?1")?,
        ))
    });
    let previous = match previous {
        Some(r) => Some(r?),
        None => None,
    };

    clear(conn, view_id)?;

    conn.execute(
        "INSERT INTO driving_file_registry \
         (view_id, original_path, content_hash, loaded_at, \
          prev_hash, prev_loaded_at, prev_windows, prev_columns, prev_rows, prev_cells) \
         VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%fZ','now'), \
                 ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            view_id.0,
            original_path,
            content_hash,
            previous.as_ref().map(|p| &p.0),
            previous.as_ref().map(|p| &p.1),
            previous.as_ref().map(|p| p.2),
            previous.as_ref().map(|p| p.3),
            previous.as_ref().map(|p| p.4),
            previous.as_ref().map(|p| p.5),
        ],
    )?;

    let mut meta_stmt =
        conn.prepare("INSERT INTO driven_column_meta (view_id, col_id, decl_json) VALUES (?1, ?2, ?3)")?;
    let mut report = LoadReport::default();

    for witness in doc
        .descendants()
        .filter(|n| n.has_tag_name("listWit"))
        .flat_map(|list_wit| list_wit.descendants())
        .filter(|n| n.has_tag_name("witness"))
    {
        let Some(col_id) = xml_id(witness) else {
            report.skipped.push(SkippedConstruct {
                element: qualified_name(witness),
                window_id: None,
                reason: SkipReason::NoXmlId,
            });
            continue;
        };
        let decl = standalone_declaration(&doc, witness);
        meta_stmt.execute(params![view_id.0, col_id, decl])?;
    }
    drop(meta_stmt);

    let mut window_stmt =
        conn.prepare("INSERT INTO driven_window (view_id, window_id, window_idx, label) VALUES (?1, ?2, ?3, ?4)")?;
    let mut column_stmt =
        conn.prepare("INSERT INTO driven_column (view_id, window_id, col_id, sort_index) VALUES (?1, ?2, ?3, ?4)")?;

    let mut alignment_stmt = conn.prepare(
        "INSERT INTO driven_alignment \
             (view_id, window_id, alignment_id, alignment_idx, kind, type) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    let mut cell_stmt = conn.prepare(
        "INSERT INTO driven_cell \
             (view_id, window_id, alignment_id, alignment_idx, col_idx, pointer_text) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;

    // `window_idx` counts only the windows actually stored, so a
    // skipped `<linkGrp>` cannot leave a gap: the column is documented
    // as declaration order, and an enumerate() over the unfiltered
    // sequence would offset every window after the first skip.
    let mut window_idx: i64 = 0;
    for link_grp in doc.descendants().filter(|n| n.has_tag_name("linkGrp")) {
        let Some(window_id) = xml_id(link_grp) else {
            report.skipped.push(SkippedConstruct {
                element: qualified_name(link_grp),
                window_id: None,
                reason: SkipReason::NoXmlId,
            });
            // The group takes its rows with it: they have no window to
            // hang on. Naming only the group would leave the declared
            // counts short by an amount the report cannot explain, which
            // is the gap these rows exist to close — so each lost row is
            // named too, against the group that could not be stored.
            for orphan in link_grp.children().filter(|n| n.is_element()) {
                report.skipped.push(SkippedConstruct {
                    element: qualified_name(orphan),
                    window_id: None,
                    reason: SkipReason::WindowNotStored,
                });
            }
            continue;
        };
        let label = link_grp.attribute("n");
        let domains: Vec<&str> = link_grp
            .attribute("domains")
            .map(|d| d.split_whitespace().map(strip_hash).collect())
            .unwrap_or_default();

        window_stmt.execute(params![view_id.0, window_id, window_idx, label])?;
        report.windows += 1;

        for (sort_index, col_id) in domains.iter().enumerate() {
            column_stmt.execute(params![view_id.0, window_id, col_id, sort_index as i64])?;
            report.columns += 1;
        }

        // Anything else the `<linkGrp>` holds. Three exclusions:
        //
        // * elements only — a roxmltree `children()` walk also yields the whitespace and comments
        //   between them, and reporting those would drown the real finding in one entry per
        //   newline;
        // * `<link>` and `<ptr>`, which are what the loop below reads;
        // * a nested `<linkGrp>`. TEI's content model is `(model.descLike*, (link | ptr)+)`, so one
        //   cannot legally hold another — but the window scan above is over `descendants()` and has
        //   already stored the inner one as a window. Reporting it here would name a window as
        //   unloaded while its rows sit in the grid, so it is excluded rather than guarded: nothing
        //   here validates TEI, and singling out one invalidity would imply the others are checked.
        for unexpected in link_grp.children().filter(|n| {
            n.is_element() && !n.has_tag_name("link") && !n.has_tag_name("ptr") && !n.has_tag_name("linkGrp")
        }) {
            report.skipped.push(SkippedConstruct {
                element: qualified_name(unexpected),
                window_id: Some(window_id.to_string()),
                reason: SkipReason::UnexpectedChild,
            });
        }

        // Same rule one level down: only stored rows advance the index.
        // `<link>` and `<ptr>` share the sequence, so they are read in one
        // pass — `alignment_idx` is declaration order across both, which
        // is what the renderer pages by.
        let mut alignment_idx: i64 = 0;
        for child in link_grp.children().filter(|n| n.has_tag_name("link") || n.has_tag_name("ptr")) {
            let is_ptr = child.has_tag_name("ptr");
            let Some(alignment_id) = xml_id(child) else {
                report.skipped.push(SkippedConstruct {
                    element: qualified_name(child),
                    window_id: Some(window_id.to_string()),
                    reason: SkipReason::NoXmlId,
                });
                continue;
            };

            // A `<ptr>` points at one node; a `<link>` at one per
            // `@domains` entry. Splitting a `<ptr>`'s `@target` would
            // read a single URI containing a space as several pointers.
            let targets: Vec<&str> = match child.attribute("target") {
                Some(t) if is_ptr => vec![t],
                Some(t) => t.split_whitespace().collect(),
                None => Vec::new(),
            };

            // The arity contract is the `<link>`'s alone: it is what
            // makes a target's *position* mean a column. A `<ptr>` is
            // not positional — it assembles one node into the window —
            // so it has no arity to check.
            if !is_ptr && targets.len() != domains.len() {
                return Err(IrError::InvalidConfig(format!(
                    "driving file arity mismatch: <linkGrp xml:id=\"{window_id}\"> declares \
                     {domain_count} domain(s) but <link xml:id=\"{alignment_id}\"> has \
                     {target_count} target(s)",
                    domain_count = domains.len(),
                    target_count = targets.len(),
                )));
            }

            // The alignment itself, before its targets: `kind` and
            // `type` describe it, and nothing about either is
            // per-column.
            alignment_stmt.execute(params![
                view_id.0,
                window_id,
                alignment_id,
                alignment_idx,
                if is_ptr { "ptr" } else { "link" },
                child.attribute("type"),
            ])?;

            // `col_idx` is a `@domains` position for a `<link>`. For a
            // `<ptr>` it is only where the node enters the band — 0,
            // unconditionally — and asserts nothing about that column.
            for (col_idx, target) in targets.iter().enumerate() {
                cell_stmt.execute(params![
                    view_id.0,
                    window_id,
                    alignment_id,
                    alignment_idx,
                    col_idx as i64,
                    target,
                ])?;
                report.cells += 1;
            }
            report.rows += 1;
            alignment_idx += 1;
        }
        window_idx += 1;
    }

    // The skips describe the file just loaded, so they are written
    // here with it rather than handed back only in the load response:
    // the driving-file report reads from the DB after the load returns.
    {
        let mut skip_stmt = conn.prepare(
            "INSERT INTO driving_file_skip (view_id, seq, element, window_id, reason) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for (seq, skip) in report.skipped.iter().enumerate() {
            skip_stmt.execute(params![
                view_id.0,
                seq as i64,
                skip.element,
                skip.window_id,
                skip.reason.as_str(),
            ])?;
        }
    }

    // Materialise the union axis now that every window's columns are
    // in. Every window of a view paints on the same axis, so deriving
    // it per paint meant joining `driven_column` to `driven_window` across
    // all of them — 5,580 rows to answer a six-value question on the
    // Bibles corpus, measured at 2.86 ms, which was 32% of the time to
    // paint one window.
    //
    // Written here rather than lazily on first read because this is
    // the only place it can change: `driven_column` has exactly one
    // writer, a few lines above. A load rewrites the axis; nothing
    // else can invalidate it.
    //
    // The order is the contract: the first window that declares a
    // column fixes its position, and `window_idx` — not `window_id` —
    // is declaration order. (In the Bibles corpus `AMO.1` sorts first
    // by text but is window 518, so ordering by id would take "first
    // appearance" from the wrong window.)
    super::driven_grid_read::rebuild_axis(conn, view_id)?;

    // Every cell just inserted above starts NULL/NULL, so `resolve`
    // reports a change iff at least one cell is not a declared absence
    // (`#nil` stays NULL/NULL through resolve too) — i.e. iff this load
    // actually altered what the view renders. Bumped here with the same
    // raw `UPDATE` `view_config::set`/`LifecycleTx` use elsewhere: `load`
    // only has `&Connection`, not a `LifecycleTx`, to call their helper
    // through.
    if super::driving_file_resolve::resolve(conn, view_id)?.changed {
        conn.execute(
            "UPDATE views SET cache_generation = cache_generation + 1 WHERE id = ?1",
            params![view_id.0],
        )?;
    }

    Ok(report)
}

/// Wholesale-remove a view's driving-file registry and every row it
/// owns.
///
/// `driven_window`, `driven_column_meta`, `driven_axis` and `driving_file_registry`
/// each reference `views(id)` directly (not one another) and CASCADE
/// off it, so a view delete alone would clear all of them — but a
/// *reload* keeps the view and must clear them itself. `driven_column`
/// and `driven_cell` in turn CASCADE off `driven_window`, so deleting
/// `driven_window` rows is sufficient for those two.
pub fn clear(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    conn.execute("DELETE FROM driving_file_registry WHERE view_id = ?1", params![view_id.0])?;
    conn.execute("DELETE FROM driven_window WHERE view_id = ?1", params![view_id.0])?;
    conn.execute("DELETE FROM driven_column_meta WHERE view_id = ?1", params![view_id.0])?;
    conn.execute("DELETE FROM driven_axis WHERE view_id = ?1", params![view_id.0])?;
    conn.execute("DELETE FROM driving_file_skip WHERE view_id = ?1", params![view_id.0])?;
    Ok(())
}
