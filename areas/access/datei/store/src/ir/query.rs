//! typed read API: subtree fetch + bulk attribute load.
//!
//! Callers outside the `ir` module must not
//! construct raw SQL. This module exposes the read shapes needed by
//! `crate::viewer::render` (and by the pipeline glue layer).
//!
//! A subtree slice is `(root_node_id, doc_order_end)` — the inclusive
//! `[root.doc_order .. doc_order_end]` range covers every descendant
//! plus the root itself. `fetch_range_nodes` returns those rows in
//! ascending `doc_order`, which is the order the renderer walks them.
//!
//! `fetch_attributes_bulk` loads every attribute for a slice in one
//! prepared statement, chunking the `IN (...)` clause to stay below
//! `SQLITE_MAX_VARIABLE_NUMBER` (default 32766; we use 900 for safety —
//! plenty of headroom and one chunk for any realistic chunk size).
//!
//! Helper return shapes are deliberately tiny structs (not full
//! `NodeRow`) so the renderer doesn't pay for fields it doesn't use.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};

use super::db::IrDb;
use super::error::IrError;
use super::types::{AttrRow, Gap, NodeId, NodeKind, RenderEvent, SourceFileId, ViewId};
use crate::prefix::{BEHAVIOUR_PREFIX, LEVEL_PREFIX, NO_PREFIX};

/// SQL `LIKE` pattern matching every marker class starting with `prefix`.
/// The prefixes have no `%` or `_`, so they need no escaping.
fn like_prefix(prefix: &str) -> String {
    format!("{prefix}%")
}

/// Return the `element_name` of a single node, if it is an element
/// node that carries one. Used by the chunk-label composer to learn a
/// chunk root's element name for auto-routing (`ElementByOccurrence`
/// parts that name the split element read the root node itself).
pub fn element_name_for_node(conn: &Connection, node_id: crate::ir::types::NodeId) -> Result<Option<String>, IrError> {
    use rusqlite::OptionalExtension;
    let name: Option<String> = conn
        .query_row("SELECT element_name FROM nodes WHERE id = ?1", params![node_id.0], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional()?
        .flatten();
    Ok(name)
}

/// The last `(node_id, doc_order, xml_id)` of the element named
/// `element_name` in `source_file_id` with `doc_order < before`, or `None`
/// when none precedes `before`. An occurrence at `before` is not returned.
/// One index seek, reading a single row.
pub fn milestone_seed_before(
    conn: &Connection,
    source_file_id: SourceFileId,
    element_name: &str,
    before: i64,
) -> Result<Option<(NodeId, i64, Option<String>)>, IrError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, doc_order, xml_id FROM nodes \
         INDEXED BY idx_nodes_source_element_doc_order \
         WHERE source_file_id = ?1 AND element_name = ?2 AND doc_order < ?3 \
         ORDER BY doc_order DESC LIMIT 1",
    )?;
    let row = stmt
        .query_row(params![source_file_id.0, element_name, before], |r| {
            Ok((NodeId(r.get::<_, i64>(0)?), r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?))
        })
        .optional()?;
    Ok(row)
}

/// Ordered `(node_id, doc_order, xml_id)` for every element named
/// `element_name` in `source_file_id` with `from <= doc_order < to_excl`,
/// sorted by document order. A range seek on
/// `idx_nodes_source_element_doc_order`.
pub fn milestone_occurrences_in_range(
    conn: &Connection,
    source_file_id: SourceFileId,
    element_name: &str,
    from: i64,
    to_excl: i64,
) -> Result<Vec<(NodeId, i64, Option<String>)>, IrError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, doc_order, xml_id FROM nodes \
         INDEXED BY idx_nodes_source_element_doc_order \
         WHERE source_file_id = ?1 AND element_name = ?2 \
           AND doc_order >= ?3 AND doc_order < ?4 \
         ORDER BY doc_order",
    )?;
    let rows = stmt
        .query_map(params![source_file_id.0, element_name, from, to_excl], |r| {
            Ok((NodeId(r.get::<_, i64>(0)?), r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Ordered `(node_id, doc_order, unit, xml_id)` for every `<milestone>`
/// in `source_file_id` with `from <= doc_order < to_excl`, sorted by
/// document order. `unit` is the element's `@unit`
/// value, or `None` when absent; the LEFT JOIN keeps unit-less milestones
/// and cannot fan out (`attributes` is keyed `(node_id, name)`). A range
/// seek on `idx_nodes_source_element_doc_order`.
#[allow(clippy::type_complexity)]
pub fn milestone_with_unit_in_range(
    conn: &Connection,
    source_file_id: SourceFileId,
    from: i64,
    to_excl: i64,
) -> Result<Vec<(NodeId, i64, Option<String>, Option<String>)>, IrError> {
    let mut stmt = conn.prepare_cached(
        "SELECT n.id, n.doc_order, a.value, n.xml_id \
         FROM nodes n INDEXED BY idx_nodes_source_element_doc_order \
         LEFT JOIN attributes a ON a.node_id = n.id AND a.name = 'unit' \
         WHERE n.source_file_id = ?1 AND n.element_name = 'milestone' \
           AND n.doc_order >= ?2 AND n.doc_order < ?3 \
         ORDER BY n.doc_order",
    )?;
    let rows = stmt
        .query_map(params![source_file_id.0, from, to_excl], |r| {
            Ok((
                NodeId(r.get::<_, i64>(0)?),
                r.get::<_, i64>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// One `(node_id, doc_order, unit, xml_id)` per distinct `@unit` value
/// (the unit-less group included) among the `<milestone>` elements of
/// `source_file_id` with `doc_order < before`: the occurrence with the
/// greatest `doc_order` in its group. Sorted by document order.
///
/// `MAX(n.doc_order)` is the only min/max aggregate, so SQLite takes the
/// bare columns `n.id` and `n.xml_id` from that same row. Not bounded: it
/// reads every `<milestone>` before `before` (an index search on `nodes`,
/// then a GROUP BY over a temp b-tree), so its cost grows with `before`.
#[allow(clippy::type_complexity)]
pub fn milestone_unit_seeds_before(
    conn: &Connection,
    source_file_id: SourceFileId,
    before: i64,
) -> Result<Vec<(NodeId, i64, Option<String>, Option<String>)>, IrError> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.value, MAX(n.doc_order), n.id, n.xml_id \
         FROM nodes n INDEXED BY idx_nodes_source_element_doc_order \
         LEFT JOIN attributes a ON a.node_id = n.id AND a.name = 'unit' \
         WHERE n.source_file_id = ?1 AND n.element_name = 'milestone' \
           AND n.doc_order < ?2 \
         GROUP BY a.value \
         ORDER BY MAX(n.doc_order)",
    )?;
    let rows = stmt
        .query_map(params![source_file_id.0, before], |r| {
            Ok((
                NodeId(r.get::<_, i64>(2)?),
                r.get::<_, i64>(1)?,
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// One configurable milestone kind, resolved for the Milestone handling
/// tab (data only — the Maud rendering lives in `web::ui`).
pub struct MilestoneKindRow {
    /// The kind token (`data-ms-{kind}-*`): lowercase element name, or
    /// `milestone-{unit}` for the per-unit `<milestone>` kinds.
    pub kind: String,
    /// Human label (e.g. `pb`, `handShift`, `milestone [chapter]`).
    pub label: String,
    /// The source element name observed attributes are read from
    /// (always the bare element — `pb`, `milestone`, …).
    pub element_name: String,
    /// Effective propagation mode (stored value or preset fallback).
    pub mode: crate::config::PropagationMode,
    /// Attribute names enabled for `some` mode (empty otherwise).
    pub enabled_attrs: Vec<String>,
    /// Carry-in-as-element toggle.
    pub carry_in: bool,
    /// Distinct attribute names observed on this kind's element, sorted —
    /// the checkbox universe for `some`. Includes `xml:id` when any
    /// occurrence carries one (it lives in `nodes.xml_id`, outside the
    /// `attributes` table).
    pub observed_attrs: Vec<String>,
}

/// Gather the per-kind rows for the Milestone handling tab.
///
/// Kinds are the P5 `is_milestone` registry elements present in the
/// view; the generic `<milestone>` is expanded into one row per observed
/// `@unit`. Each row's effective config is resolved (stored value or
/// code-level preset). Ordered deterministically by kind token.
pub fn milestone_tab_rows(conn: &Connection, view_id: ViewId) -> Result<Vec<MilestoneKindRow>, IrError> {
    let element_names = list_milestone_elements_in_view(conn, view_id)?;
    // One SQL read for every stored milestone_prop.* row in the view.
    // Kinds absent from the map fall back to the code-level preset via
    // `milestone_prop_preset_config` — same "absent → preset" rule the
    // render path uses.
    let stored = crate::ir::view_config::list_milestone_props_for_view(conn, view_id)?;
    // Observed attributes for every milestone element in one batch (a
    // fixed handful of queries over all names at once), rather than a
    // per-name fan-out. `element_names` are the stored spellings, so the
    // lookup is by that exact name.
    let observed_by_element = milestone_observed_attrs_by_element(conn, view_id, &element_names)?;
    let mut rows: Vec<MilestoneKindRow> = Vec::new();

    for element_name in &element_names {
        let lower = element_name.to_lowercase();
        let observed = observed_by_element.get(element_name).cloned().unwrap_or_default();

        if lower == "milestone" {
            let mut units = distinct_milestone_units(conn, view_id)?;
            units.sort();
            for unit in units {
                let kind = crate::tei::milestone_kind_for_unit(unit.as_deref());
                let label = match &unit {
                    Some(u) => format!("milestone [{u}]"),
                    None => "milestone".to_string(),
                };
                rows.push(build_milestone_row(&stored, &kind, &label, element_name, &observed));
            }
        } else {
            rows.push(build_milestone_row(&stored, &lower, &lower, element_name, &observed));
        }
    }

    rows.sort_by(|a, b| a.kind.cmp(&b.kind));
    Ok(rows)
}

fn build_milestone_row(
    stored: &std::collections::HashMap<String, crate::config::MilestonePropConfig>,
    kind: &str,
    label: &str,
    element_name: &str,
    observed_attrs: &[String],
) -> MilestoneKindRow {
    let cfg = stored
        .get(kind)
        .cloned()
        .unwrap_or_else(|| crate::ir::view_config::milestone_prop_preset_config(kind));
    MilestoneKindRow {
        kind: kind.to_string(),
        label: label.to_string(),
        element_name: element_name.to_string(),
        mode: cfg.mode,
        enabled_attrs: cfg.attrs,
        carry_in: cfg.carry_in,
        observed_attrs: observed_attrs.to_vec(),
    }
}

/// Observed attribute names per milestone element in the view, for every
/// name in `element_names` at once.
///
/// The milestone's OWN attributes — NOT the public
/// `list_attributes_for_element_in_view` (which would add `ms-*` options
/// and recurse). The tab's `some`-mode checkboxes are the milestone's
/// real attribute names, plus `xml:id` when any occurrence carries one
/// (stored on `nodes.xml_id`, not in `attributes`), kept consistent with
/// what `all`-mode propagation emits.
///
/// A fixed set of queries scanning `element_name IN (all names)` once,
/// bucketed per element in Rust — not a per-name fan-out. `element_names`
/// are the stored spellings straight from `list_element_names_for_view`,
/// so no casing re-resolution is needed.
fn milestone_observed_attrs_by_element(
    conn: &Connection,
    view_id: ViewId,
    element_names: &[String],
) -> Result<std::collections::HashMap<String, Vec<String>>, IrError> {
    use std::collections::{BTreeSet, HashMap};

    let mut names_by_element: HashMap<String, BTreeSet<String>> =
        element_names.iter().map(|n| (n.clone(), BTreeSet::new())).collect();
    if element_names.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = name_placeholders(element_names.len());
    let binds = || -> Vec<Box<dyn rusqlite::ToSql>> {
        let mut v: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(view_id.0)];
        for n in element_names {
            v.push(Box::new(n.clone()));
        }
        v
    };

    // Source 1: TEI XML attribute names, per element.
    {
        let sql = format!(
            "SELECT DISTINCT n.element_name, a.name \
             FROM attributes a \
             JOIN nodes n        ON n.id = a.node_id \
             JOIN view_files vf  ON vf.source_file_id = n.source_file_id \
             WHERE vf.view_id = ? \
               AND vf.kind = 'tei' \
               AND n.kind = 'element' \
               AND n.element_name IN ({placeholders})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let held = binds();
        let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
        let rows = stmt.query_map(refs.as_slice(), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (element, attr) = row?;
            names_by_element.entry(element).or_default().insert(attr);
        }
    }

    // Source 2: projected marker classes (`behaviour` / `pb-level`), per
    // element — the renderer emits these as `data-…` attributes.
    {
        let sql = format!(
            "SELECT DISTINCT n.element_name, m.class_name \
             FROM node_marker_classes m \
             JOIN nodes n        ON n.id = m.node_id \
             JOIN view_files vf  ON vf.source_file_id = n.source_file_id \
             WHERE vf.view_id = ? \
               AND vf.kind = 'tei' \
               AND n.kind = 'element' \
               AND n.element_name IN ({placeholders}) \
               AND ( m.class_name LIKE '{behaviour_like}' \
                  OR m.class_name LIKE '{level_like}' )",
            behaviour_like = like_prefix(BEHAVIOUR_PREFIX),
            level_like = like_prefix(LEVEL_PREFIX),
        );
        let mut stmt = conn.prepare(&sql)?;
        let held = binds();
        let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
        let rows = stmt.query_map(refs.as_slice(), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (element, class_name) = row?;
            let set = names_by_element.entry(element).or_default();
            if class_name.starts_with(BEHAVIOUR_PREFIX) {
                set.insert("behaviour".to_string());
            } else if class_name.starts_with(LEVEL_PREFIX) {
                set.insert("pb-level".to_string());
            }
        }
    }

    // Source 3: `xml:id` presence, per element (stored on `nodes.xml_id`,
    // not in `attributes`). Front of the list, matching the prior order.
    let mut xml_id_elements: BTreeSet<String> = BTreeSet::new();
    {
        let sql = format!(
            "SELECT DISTINCT n.element_name \
             FROM nodes n \
             JOIN view_files vf ON vf.source_file_id = n.source_file_id \
             WHERE vf.view_id = ? \
               AND vf.kind = 'tei' \
               AND n.kind = 'element' \
               AND n.element_name IN ({placeholders}) \
               AND n.xml_id IS NOT NULL"
        );
        let mut stmt = conn.prepare(&sql)?;
        let held = binds();
        let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
        let rows = stmt.query_map(refs.as_slice(), |r| r.get::<_, String>(0))?;
        for row in rows {
            xml_id_elements.insert(row?);
        }
    }

    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for (element, set) in names_by_element {
        let mut names: Vec<String> = set.into_iter().collect();
        if xml_id_elements.contains(&element) && !names.iter().any(|n| n == "xml:id") {
            names.insert(0, "xml:id".to_string());
        }
        out.insert(element, names);
    }
    Ok(out)
}

/// Distinct `@unit` values observed on `<milestone>` in the view
/// (including `None` for unit-less occurrences).
fn distinct_milestone_units(conn: &Connection, view_id: ViewId) -> Result<Vec<Option<String>>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT a.value \
         FROM nodes n \
         JOIN view_files vf ON vf.source_file_id = n.source_file_id \
         LEFT JOIN attributes a ON a.node_id = n.id AND a.name = 'unit' \
         WHERE vf.view_id = ?1 AND vf.kind = 'tei' \
           AND n.kind = 'element' AND n.element_name = 'milestone'",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| r.get::<_, Option<String>>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Return `(element_name, count)` pairs for every element node
/// belonging to a view's bound TEI files.
///
/// `count` is the number of source files in which the element
/// appears at least once (per-file presence, not total
/// occurrences). Powers the count column in `view_elements_handler`.
///
/// Scoped through `view_files` to exactly the files the operator bound
/// to the view, not every TEI file in the project — and not through
/// `route_map`, which holds nothing for a view with no chunking.
pub fn list_element_names_for_view(conn: &Connection, view_id: ViewId) -> Result<Vec<(String, usize)>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT n.element_name, COUNT(DISTINCT n.source_file_id) AS file_count \
         FROM nodes n \
         WHERE n.kind = 'element' \
           AND n.element_name IS NOT NULL \
           AND n.source_file_id IN ( \
               SELECT source_file_id FROM view_files \
               WHERE view_id = ?1 AND kind = 'tei' \
           ) \
         GROUP BY n.element_name \
         ORDER BY n.element_name",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| {
            let name: String = r.get(0)?;
            let count: i64 = r.get(1)?;
            Ok((name, count as usize))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Return the distinct element names in a view's bound TEI files
/// (same scoping as [`list_element_names_for_view`]).
///
/// The counting sibling spends a temp B-tree over every element node to
/// derive its per-name file count; this one is an index-only scan of
/// `idx_nodes_element_name`. Use it wherever the count is not needed.
///
/// Filters on `element_name IS NOT NULL` rather than `kind = 'element'`:
/// the two select the same rows (only element nodes carry a name), but
/// the `kind` predicate makes SQLite build an automatic index on `kind`
/// and abandon `idx_nodes_element_name`.
///
/// The view's files come from `view_files`, not from the chunk roots in
/// `route_map`: that table is empty for a view with no chunking, so
/// deriving the file set from it would report such a view as holding no
/// elements at all.
pub fn list_distinct_element_names_for_view(conn: &Connection, view_id: ViewId) -> Result<Vec<String>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT n.element_name \
         FROM nodes n \
         WHERE n.element_name IS NOT NULL \
           AND n.source_file_id IN ( \
               SELECT source_file_id FROM view_files \
               WHERE view_id = ?1 AND kind = 'tei' \
           ) \
         ORDER BY n.element_name",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Which document section(s) an element name occurs in.
///
/// Computed by [`rebuild_element_section_membership_in_conn`] and read
/// back by [`element_section_membership_for_view`]. Both flags false
/// means the name occurs under neither `<text>` nor `<teiHeader>`
/// (e.g. the `<TEI>` / `<teiCorpus>` wrapper itself).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SectionMembership {
    pub in_text: bool,
    pub in_header: bool,
}

/// For every element name present in a view's bound TEI files (scoped
/// exactly like [`list_element_names_for_view`]),
/// report whether it occurs under `<text>` and/or under `<teiHeader>`.
/// Keyed by **lowercased** element name to match the
/// `view_edited_styles` slug the Elements-tab UI keys on.
///
/// Containment uses the load interval model: a node N is a descendant
/// of a section root A iff they share a `source_file_id` and
/// `N.doc_order BETWEEN A.doc_order AND A.subtree_end` (inclusive — the
/// last descendant sits exactly at `subtree_end`, and a root satisfies
/// its own interval). Section roots are located by name (`text` /
/// `teiHeader`), not via `route_map` (chunk roots are not section
/// roots). A file may carry several `<text>` / `<teiHeader>` roots
/// (teiCorpus, multiple `<TEI>`); membership is "under **any** such
/// root", handled by the `EXISTS` subqueries.
/// # Why this is not one SQL statement
///
/// Expressed in SQL this needs two `EXISTS` subqueries under a
/// `GROUP BY lower(element_name)`, and they are correlated: SQLite
/// evaluates both once per element node. The asymmetry it cannot
/// exploit is that a corpus holds a few thousand section roots against
/// millions of element nodes, and the answer is a few dozen distinct
/// names. Loading the roots once, indexing them per file, and streaming
/// the element rows past them replaces those per-node subqueries with a
/// per-node interval search.
///
/// This is the *compute*: the result is persisted into
/// `element_section_membership` by
/// [`rebuild_element_section_membership_in_conn`] and read back cheaply
/// by [`element_section_membership_for_view`].
pub fn compute_element_section_membership(
    conn: &Connection,
    view_id: ViewId,
) -> Result<std::collections::HashMap<String, SectionMembership>, IrError> {
    use std::collections::{HashMap, HashSet};

    // 1. Scope: exactly the TEI files bound to the view. Read from
    // `view_files` rather than from chunk roots — `route_map` is empty
    // for a view with no chunking, which would scope this to nothing.
    let scoped: HashSet<i64> = {
        let mut stmt = conn.prepare(
            "SELECT source_file_id FROM view_files \
             WHERE view_id = ?1 AND kind = 'tei'",
        )?;
        let rows = stmt.query_map(params![view_id.0], |r| r.get::<_, i64>(0))?;
        rows.collect::<Result<_, _>>()?
    };
    if scoped.is_empty() {
        return Ok(HashMap::new());
    }

    // 2. Section roots, keyed by file. A file may carry several `<text>`
    // / `<teiHeader>` roots (teiCorpus, multiple `<TEI>`) — up to 124
    // `<text>` roots in one file on the reference corpus — so this is a
    // list per file per section, and membership is "under ANY of them".
    // Located by name, not via `route_map`: chunk roots are not section
    // roots.
    #[derive(Default)]
    struct FileRoots {
        /// `(doc_order, subtree_end)` sorted by `doc_order`.
        text: Vec<(i64, i64)>,
        header: Vec<(i64, i64)>,
    }
    let mut roots: HashMap<i64, FileRoots> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT source_file_id, element_name, doc_order, subtree_end \
             FROM nodes \
             WHERE element_name IN ('text', 'teiHeader')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        for row in rows {
            let (sf, name, lo, hi) = row?;
            if !scoped.contains(&sf) {
                continue;
            }
            let entry = roots.entry(sf).or_default();
            // `element_name` is compared case-sensitively to match the
            // load spelling.
            if name == "text" {
                entry.text.push((lo, hi));
            } else {
                entry.header.push((lo, hi));
            }
        }
        for entry in roots.values_mut() {
            entry.text.sort_unstable();
            entry.header.sort_unstable();
        }
    }

    /// Is `doc_order` inside any `(lo, hi)` interval?
    ///
    /// Intervals are sorted by `lo`, so the candidates are the prefix
    /// with `lo <= doc_order`. That prefix is scanned in reverse
    /// because section roots are siblings: the nearest preceding root is
    /// almost always the container, and a hit returns immediately. A
    /// miss walks the whole prefix, which is bounded by the number of
    /// roots in one file. Reverse order also keeps the nested case
    /// correct, where several intervals straddle one `doc_order`.
    /// Bounds are inclusive at both ends — a root satisfies its own
    /// interval, and its last descendant sits exactly at `subtree_end`.
    fn contained(intervals: &[(i64, i64)], doc_order: i64) -> bool {
        let upper = intervals.partition_point(|(lo, _)| *lo <= doc_order);
        intervals[..upper].iter().rev().any(|(_, hi)| doc_order <= *hi)
    }

    // 3. Stream every scoped element node once, OR-ing its membership
    // into the per-name accumulator. The scoping predicate stays in SQL
    // (it more than halves the rows crossing the boundary on the
    // reference corpus: 1.9 M of 4.4 M).
    let mut out: HashMap<String, SectionMembership> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT n.source_file_id, n.element_name, n.doc_order \
         FROM nodes n \
         WHERE n.kind = 'element' \
           AND n.element_name IS NOT NULL \
           AND n.source_file_id IN ( \
               SELECT source_file_id FROM view_files \
               WHERE view_id = ?1 AND kind = 'tei' \
           )",
    )?;
    let rows = stmt.query_map(params![view_id.0], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
    })?;
    for row in rows {
        let (sf, name, doc_order) = row?;
        let Some(file_roots) = roots.get(&sf) else {
            // In scope but carrying no section root at all: nothing can
            // contain it, yet the name must still appear in the result
            // with both flags false (the `<TEI>` wrapper case).
            out.entry(name.to_ascii_lowercase()).or_default();
            continue;
        };
        let entry = out.entry(name.to_ascii_lowercase()).or_default();
        // Skip the interval search once a name is already known to
        // occur in a section — the aggregate is a plain OR.
        if !entry.in_text && contained(&file_roots.text, doc_order) {
            entry.in_text = true;
        }
        if !entry.in_header && contained(&file_roots.header, doc_order) {
            entry.in_header = true;
        }
    }
    Ok(out)
}

/// For every element name present in a view's bound TEI files, whether
/// it occurs under `<text>` and/or `<teiHeader>`. Keyed by lowercased
/// element name.
///
/// Reads the persisted `element_section_membership` table (populated by
/// [`rebuild_element_section_membership_in_conn`] at derived-rebuild),
/// so a config-page load is a cheap indexed scan rather than a walk of
/// the view's whole element node set.
pub fn element_section_membership_for_view(
    conn: &Connection,
    view_id: ViewId,
) -> Result<std::collections::HashMap<String, SectionMembership>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT element_name, in_text, in_header \
         FROM element_section_membership \
         WHERE view_id = ?1",
    )?;
    let rows = stmt.query_map(params![view_id.0], |r| {
        Ok((
            r.get::<_, String>(0)?,
            SectionMembership {
                in_text: r.get::<_, i64>(1)? != 0,
                in_header: r.get::<_, i64>(2)? != 0,
            },
        ))
    })?;
    rows.collect::<Result<_, _>>().map_err(Into::into)
}

/// Return distinct `(parent_name, child_name, occurrence_count)` tuples
/// observed across the TEI files bound to `view_id` (via `view_files.kind = 'tei'`).
///
/// `parent_name` is `None` for root elements (nodes whose `parent_id`
/// is NULL). `occurrence_count` is the total number of times that
/// exact parent → child edge appears in the IR — useful for future
/// weighting/sorting, though the initial tree UI treats presence, not
/// frequency, as the signal.
///
/// The Page Setup tab derives its element picker tree from this
/// result on demand: no load-time materialisation, no separate
/// tree tables. The caller composes a nested `ElementTreeNode`
/// structure from the flat edge list.
///
/// Ordering is `(parent_name, child_name)` ascending with NULL
/// parents sorted first, so the caller can rely on stable output
/// without re-sorting.
/// A structural element node's identity for building the split-picker's
/// containment-path tree: its id, parent, element name, and the `@type`
/// value that distinguishes divisional tiers (`book` / `chapter` / …).
pub struct StructuralNode {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub element_name: String,
    pub type_attr: Option<String>,
}

/// Every element node in the view whose name is in `allow` (the TEI
/// division allow-list), with its `parent_id` and `@type`. The picker
/// builds distinct containment paths from these in Rust — one SQL pass,
/// no per-node walk. `parent_id` links a node to its parent even when the
/// parent is not itself structural (the picker only keeps chains whose
/// every member is allow-listed, but the raw parent link is needed to
/// reconstruct them).
pub fn list_structural_nodes_for_view(
    conn: &Connection,
    view_id: ViewId,
    allow: &[&str],
) -> Result<Vec<StructuralNode>, IrError> {
    if allow.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = name_placeholders(allow.len());
    let sql = format!(
        "SELECT n.id, n.parent_id, n.element_name, \
                (SELECT a.value FROM attributes a \
                  WHERE a.node_id = n.id AND a.name = 'type') AS type_attr \
         FROM nodes n \
         WHERE n.kind = 'element' AND n.element_name IN ({placeholders}) \
           AND n.source_file_id IN ( \
               SELECT source_file_id FROM view_files \
               WHERE view_id = ? AND kind = 'tei') \
         ORDER BY n.doc_order"
    );
    let mut held: Vec<Box<dyn rusqlite::ToSql>> = Vec::with_capacity(allow.len() + 1);
    for name in allow {
        held.push(Box::new(name.to_string()));
    }
    held.push(Box::new(view_id.0));
    let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(refs.as_slice(), |r| {
            Ok(StructuralNode {
                id: r.get(0)?,
                parent_id: r.get(1)?,
                element_name: r.get(2)?,
                type_attr: r.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Return the set of element names present in a view whose TEI-P5
/// definition is a milestone element (`is_milestone = true`).
///
/// Feeds the Milestone handling tab's per-kind rows
/// ([`milestone_tab_rows`]): the milestone elements present in the
/// view's bound TEI files. Rendering and the cells' milestone lookup read
/// one file's names instead ([`list_milestone_elements_in_file`]).
///
/// Composition: `list_distinct_element_names_for_view` for scoping, then
/// a static filter via `datei_engine::tei::elements::get_element_def`.
/// Element names unknown to the TEI-P5 registry are silently dropped
/// (they cannot be milestones by construction). Returned names
/// preserve the original casing from the IR (which is the source XML
/// casing, per DOM-preservation).
///
/// Sort order: ascending by element name (inherited from the
/// underlying query which already `ORDER BY`s).
pub fn list_milestone_elements_in_view(conn: &Connection, view_id: ViewId) -> Result<Vec<String>, IrError> {
    let all = list_distinct_element_names_for_view(conn, view_id)?;
    let filtered = all.into_iter().filter(|name| is_milestone_name(name)).collect();
    Ok(filtered)
}

/// The milestone element names of one file, as the IR spells them, in
/// ascending order — what the file's milestone stamping reads. An
/// index-only range of `idx_nodes_source_element_name`, proportional to
/// the file; `INDEXED BY` keeps a statistics-armed planner on it.
pub fn list_milestone_elements_in_file(
    conn: &Connection,
    source_file_id: SourceFileId,
) -> Result<Vec<String>, IrError> {
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT element_name FROM nodes \
         INDEXED BY idx_nodes_source_element_name \
         WHERE source_file_id = ?1 AND element_name IS NOT NULL \
         ORDER BY element_name",
    )?;
    let names = stmt
        .query_map(params![source_file_id.0], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(names.into_iter().filter(|n| is_milestone_name(n)).collect())
}

/// Whether `name` is a TEI-P5 milestone element, per the static
/// registry. Names the registry does not know cannot be milestones by
/// construction.
pub fn is_milestone_name(name: &str) -> bool {
    crate::tei::elements::get_element_def(name)
        .map(|d| d.is_milestone)
        .unwrap_or(false)
}

/// Return observed `(attribute_name, attribute_value)` tuples for the
/// given element in the view's bound TEI source files.
///
/// Powers the Elements-tab add-variant picker: the user picks
/// an `(attr, value)` pair to seed a new CSS variant card targeting
/// `tei-{element}[data-{attr}="{value}"]`.
///
/// # Sources
///
/// Two sources are merged so the picker matches what the renderer
/// actually emits on the DOM (`dom_generator_ir.rs`):
///
/// 1. The `attributes` table — TEI XML attributes carried verbatim onto the emitted element as
///    `data-{attr}="{value}"`.
/// 2. The `node_marker_classes` table — projected marker prefixes that the renderer converts into
///    `data-…` attributes rather than emitting them in the `class=""` list:
///    - `datei-behaviour-{n}` → `("behaviour", n)` — emitted as `data-behaviour="{n}"`.
///    - `datei-level-{n}` → `("pb-level", n)` — emitted as `data-pb-level="{n}"`. The `datei-no-*`
///      family is deliberately excluded: it's a CSS machinery class (guards ODD model conflicts)
///      and never appears on the DOM as a `data-…` attribute.
///
/// # DISTINCT / ordering
///
/// Each `(name, value)` pair appears at most once even if it occurs
/// on many nodes. Sorted `(name, value)` ascending for stable UI
/// presentation.
///
/// # Scoping
///
/// Mirrors `list_element_names_for_view`: only TEI files bound to the
/// view via `view_files.kind = 'tei'` are considered. Files bound as
/// `odd` or `css` never contribute attribute candidates.
pub fn list_attributes_for_element_in_view(
    conn: &Connection,
    view_id: ViewId,
    element_name: &str,
) -> Result<Vec<(String, String)>, IrError> {
    use std::collections::BTreeSet;

    // The element's own observed attributes (XML attrs + projected
    // marker classes).
    let mut pairs: BTreeSet<(String, String)> = element_own_attrs(conn, view_id, element_name)?.into_iter().collect();

    // Source 3: propagated milestone attributes. Every
    // non-milestone element may, at render time, carry
    // `data-ms-{kind}-{attr}` from a preceding milestone, so the
    // Elements-tab variant picker offers those as selectable options.
    // We over-offer: the options for every *propagating* milestone kind
    // in the view are surfaced on every element, with the value domain
    // taken from that kind's own observed attrs (a selector that ends up
    // matching nothing on a given element is harmless — empty match).
    //
    // Invariant: milestone elements themselves NEVER carry `data-ms-*`
    // at render (see the stamping guard in
    // `viewer::milestone_stamp::stamp_and_carry_in`). So the picker
    // must not advertise `ms-*` variants on milestone elements either —
    // one uniform rule regardless of any propagation/carry-in config.
    let target_is_milestone = crate::tei::elements::get_element_def(element_name)
        .map(|d| d.is_milestone)
        .unwrap_or(false);
    if !target_is_milestone {
        for (kind, ms_attr, value) in propagated_ms_attr_options(conn, view_id)? {
            pairs.insert((format!("ms-{kind}-{ms_attr}"), value));
        }
    }

    Ok(pairs.into_iter().collect())
}

/// Distinct element names observed as descendants of any occurrence of
/// `element_name` in the view's bound TEI files.
///
/// This is the candidate set for a DaTEI-table node part's `exclude`
/// control: excluding an element prunes its whole subtree from the
/// rendered value, so the meaningful choices are the elements that appear
/// *inside* the value element.
///
/// # Containment
///
/// The `nodes` interval model is inclusive at both ends (a subtree spans
/// `[doc_order, subtree_end]`; the last descendant sits exactly at
/// `subtree_end`). A node D is a descendant of an occurrence X iff
/// `D.source_file_id = X.source_file_id AND D.doc_order > X.doc_order AND
/// D.doc_order <= X.subtree_end`. The strict `>` excludes X itself; the
/// `<=` includes the descendant at `subtree_end`.
///
/// A nested `<X>` inside `<X>` is a descendant, so `X` can appear in its
/// own result — `exclude` prunes the subtree of *any* element of that name.
///
/// # Scoping
///
/// Only TEI files bound to the view (`view_files.kind = 'tei'`), matching
/// [`list_attributes_for_element_in_view`]. Names sorted ascending.
/// The distinct element names inside the subtrees a containment path
/// selects — the elements an operator can reach below a picked node.
///
/// `path` is a root-to-node chain: the last segment names the nodes to
/// anchor on, the preceding ones must match up their `parent_id` chain,
/// each with its own attribute predicates. A file may hold several
/// matches; the result is the union of their subtrees, including the
/// anchors themselves.
///
/// Anchor resolution runs in Rust because a segment carries attribute
/// predicates and an ancestor chain, neither of which is expressible as
/// a plain join; it uses [`crate::ir::container::node_matches`], the
/// predicate check every containment path and container definition
/// shares, `@xml:id` included. The subtree
/// read is then one statement per anchor batch.
///
/// `INDEXED BY idx_nodes_source_doc_order` is load-bearing, not a hint —
/// see [`observed_descendant_elements`]. Measured on a ~990k-node
/// corpus: 57.7 s without it, 0.33 s with. Filtering on
/// `element_name IS NOT NULL` rather than `kind = 'element'` matters for
/// the same reason: the two select identical rows, but the `kind`
/// predicate makes SQLite prefer an automatic index.
pub fn subtree_element_names_for_path(
    conn: &Connection,
    view_id: ViewId,
    path: &[crate::ir::types::SplitPathSegment],
) -> Result<Vec<String>, IrError> {
    let Some(leaf) = path.last() else {
        return Ok(Vec::new());
    };

    // Candidate anchors: the leaf segment's name, in the view's TEI
    // files. `element_name_spellings` resolves the caller's casing to
    // the spellings the DOM preserved.
    let spellings = element_name_spellings(conn, &[leaf.name.as_str()])?;
    if spellings.is_empty() {
        return Ok(Vec::new());
    }
    let names = name_placeholders(spellings.len());
    let sql = format!(
        "SELECT n.id, n.parent_id, n.source_file_id, n.doc_order, n.subtree_end \
         FROM nodes n \
         JOIN view_files vf ON vf.source_file_id = n.source_file_id \
         WHERE vf.view_id = ? AND vf.kind = 'tei' \
           AND n.element_name IN ({names}) \
           AND n.element_name IS NOT NULL \
         ORDER BY n.doc_order"
    );
    let mut binds: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(view_id.0)];
    for s in &spellings {
        binds.push(Box::new(s.clone()));
    }
    let mut stmt = conn.prepare(&sql)?;
    let candidates: Vec<(i64, Option<i64>, i64, i64, i64)> = stmt
        .query_map(rusqlite::params_from_iter(binds.iter().map(|b| b.as_ref())), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    // Keep the candidates whose own predicates hold and whose ancestor
    // chain matches the preceding segments.
    let ancestors = &path[..path.len() - 1];
    let mut anchors: Vec<(i64, i64, i64)> = Vec::new();
    for (id, parent_id, sf, doc_order, subtree_end) in candidates {
        if !crate::ir::container::node_matches(conn, id, &leaf.attributes)? {
            continue;
        }
        if ancestor_chain_matches_segments(conn, parent_id, ancestors)? {
            anchors.push((sf, doc_order, subtree_end));
        }
    }
    if anchors.is_empty() {
        return Ok(Vec::new());
    }

    // One interval read per anchor, unioned. Each is an index seek on
    // `(source_file_id, doc_order)`; the anchor count is the number of
    // occurrences of one containment path, not of one element name.
    let mut out: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut sub = conn.prepare(
        "SELECT DISTINCT d.element_name \
         FROM nodes d INDEXED BY idx_nodes_source_doc_order \
         WHERE d.source_file_id = ?1 \
           AND d.doc_order >= ?2 \
           AND d.doc_order <= ?3 \
           AND d.element_name IS NOT NULL",
    )?;
    for (sf, doc_order, subtree_end) in anchors {
        let rows = sub.query_map(params![sf, doc_order, subtree_end], |r| r.get::<_, String>(0))?;
        for name in rows {
            out.insert(name?);
        }
    }
    Ok(out.into_iter().collect())
}

/// Whether the `parent_id` chain starting at `parent` matches
/// `segments` from the innermost outwards — each segment's name (case
/// insensitively, since the DOM preserves source casing) and its
/// attribute predicates.
///
/// Extra ancestors above the outermost segment are allowed: a path is a
/// containment chain, not an absolute one.
fn ancestor_chain_matches_segments(
    conn: &Connection,
    parent: Option<i64>,
    segments: &[crate::ir::types::SplitPathSegment],
) -> Result<bool, IrError> {
    let mut cur = parent;
    for seg in segments.iter().rev() {
        let Some(id) = cur else { return Ok(false) };
        let row: Option<(String, Option<i64>)> = conn
            .query_row("SELECT element_name, parent_id FROM nodes WHERE id = ?1", params![id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
            })
            .ok();
        let Some((name, next)) = row else {
            return Ok(false);
        };
        if !name.eq_ignore_ascii_case(&seg.name) {
            return Ok(false);
        }
        if !crate::ir::container::node_matches(conn, id, &seg.attributes)? {
            return Ok(false);
        }
        cur = next;
    }
    Ok(true)
}

pub fn observed_descendant_elements(
    conn: &Connection,
    view_id: ViewId,
    element_name: &str,
) -> Result<Vec<String>, IrError> {
    // Callers name the element case-insensitively; the DOM preserves the
    // original casing. Resolve the stored spellings and match with `=` so
    // the element-name index serves the lookup (same idiom as
    // `element_own_attrs`).
    let spellings = element_name_spellings(conn, &[element_name])?;
    if spellings.is_empty() {
        return Ok(Vec::new());
    }
    // Anonymous `?` placeholders throughout (view id first, then the name
    // spellings) — mixing numbered `?1` with anonymous `?` is a parameter
    // count error in SQLite. Matches the `element_own_attrs` idiom.
    let names = name_placeholders(spellings.len());
    // `INDEXED BY idx_nodes_source_doc_order` on the descendant join is
    // load-bearing, not a hint: each ancestor occurrence `x` seeks the
    // `(source_file_id, doc_order)` range `(x.doc_order, x.subtree_end]`.
    // Without it, on a large corpus SQLite may build an automatic index on
    // `kind` alone and range-scan every node per `x` occurrence — O(N²),
    // which hangs the request (a frequent element like `div` over ~1M
    // nodes never returns). Forcing the range index keeps it a seek
    // regardless of the DB's ANALYZE state.
    let sql = format!(
        "SELECT DISTINCT d.element_name \
         FROM nodes x \
         JOIN view_files vf ON vf.source_file_id = x.source_file_id \
         JOIN nodes d INDEXED BY idx_nodes_source_doc_order \
             ON d.source_file_id = x.source_file_id \
            AND d.doc_order > x.doc_order \
            AND d.doc_order <= x.subtree_end \
         WHERE vf.view_id = ? \
           AND vf.kind = 'tei' \
           AND x.kind = 'element' \
           AND x.element_name IN ({names}) \
           AND d.kind = 'element' \
           AND d.element_name IS NOT NULL \
         ORDER BY d.element_name"
    );
    let mut binds: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(view_id.0)];
    for s in &spellings {
        binds.push(Box::new(s.clone()));
    }
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(binds.iter().map(|b| b.as_ref())), |r| {
            r.get::<_, String>(0)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Which relatives of a subject node [`relation_attribute_values`]
/// gathers. The viewer maps `dt_condition::Relation` to it: the layers
/// do not share the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelativeAxis {
    /// Every element inside the subject's subtree, the subject excluded.
    Descendant,
    /// Every element enclosing the subject up to its file's root, the
    /// subject excluded.
    Ancestor,
}

/// The `attr` value of every relative of each of `nodes` whose element
/// name is one of `spellings` (the stored spellings, see
/// [`element_name_spellings`]), in document order, keyed by subject. A
/// relative without `attr` contributes nothing; `attr == "xml:id"` reads
/// the `nodes` row (load writes no `attributes` row for it). Empty
/// `spellings` gather nothing.
pub fn relation_attribute_values(
    conn: &Connection,
    axis: RelativeAxis,
    nodes: &[NodeId],
    spellings: &[String],
    attr: &str,
) -> Result<HashMap<NodeId, Vec<String>>, IrError> {
    let mut out: HashMap<NodeId, Vec<String>> = HashMap::new();
    if nodes.is_empty() || spellings.is_empty() {
        return Ok(out);
    }
    let xml_id = attr == "xml:id";
    for chunk in nodes.chunks(IN_CLAUSE_CHUNK) {
        let sql = relation_attribute_values_sql(axis, xml_id, chunk.len(), spellings.len());
        // Bind order follows the placeholders in the SQL text, which
        // differs by axis: see `relation_attribute_values_sql`.
        let mut binds: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        let attr_bind = |binds: &mut Vec<Box<dyn rusqlite::ToSql>>| {
            if !xml_id {
                binds.push(Box::new(attr.to_string()));
            }
        };
        let name_binds = |binds: &mut Vec<Box<dyn rusqlite::ToSql>>| {
            for sp in spellings {
                binds.push(Box::new(sp.clone()));
            }
        };
        let node_binds = |binds: &mut Vec<Box<dyn rusqlite::ToSql>>| {
            for n in chunk {
                binds.push(Box::new(n.0));
            }
        };
        match axis {
            RelativeAxis::Descendant => {
                attr_bind(&mut binds);
                node_binds(&mut binds);
                name_binds(&mut binds);
            }
            RelativeAxis::Ancestor => {
                name_binds(&mut binds);
                attr_bind(&mut binds);
                node_binds(&mut binds);
            }
        }
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(binds.iter().map(|b| b.as_ref())), |r| {
                Ok((NodeId(r.get(0)?), r.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (subject, value) in rows {
            out.entry(subject).or_default().push(value);
        }
    }
    Ok(out)
}

/// The statement behind [`relation_attribute_values`]: one
/// `(subject id, value)` row per matching relative, ordered by subject
/// then relative document order. Anonymous `?` placeholders only. Their
/// order is, for [`RelativeAxis::Descendant`], the attribute name
/// (unless `xml_id`), `n_nodes` subject ids, `n_names` element
/// spellings; for [`RelativeAxis::Ancestor`], the spellings, the
/// attribute name (unless `xml_id`), then the subject ids.
///
/// Each axis is pinned to the index that turns it into a range seek:
/// - Descendants: `idx_nodes_source_doc_order` — the subject's subtree is one `doc_order` interval,
///   so `element_name IS NOT NULL` and the interval keep it a seek on `(source_file_id, doc_order)`
///   (the same reason as in [`observed_descendant_elements`]).
/// - Ancestors: `idx_nodes_source_element_doc_order` — only the upper `doc_order` bound is
///   indexable, so a `doc_order` index would scan everything before each subject. Seeking
///   `(source_file_id, element_name)` per spelling confines the scan to elements of the wanted
///   name, and the index carries `subtree_end` for the enclosing test.
pub fn relation_attribute_values_sql(axis: RelativeAxis, xml_id: bool, n_nodes: usize, n_names: usize) -> String {
    let (value_join, value, value_filter) = if xml_id {
        ("", "r.xml_id", " AND r.xml_id IS NOT NULL")
    } else {
        ("JOIN attributes a ON a.node_id = r.id AND a.name = ? ", "a.value", "")
    };
    let nodes = name_placeholders(n_nodes);
    let names = name_placeholders(n_names);
    match axis {
        RelativeAxis::Descendant => format!(
            "SELECT n.id, {value} \
             FROM nodes n \
             JOIN nodes r INDEXED BY idx_nodes_source_doc_order \
                 ON r.source_file_id = n.source_file_id \
                AND r.doc_order > n.doc_order AND r.doc_order <= n.subtree_end \
             {value_join}\
             WHERE n.id IN ({nodes}) \
               AND r.element_name IS NOT NULL \
               AND r.element_name IN ({names}){value_filter} \
             ORDER BY n.id, r.doc_order"
        ),
        RelativeAxis::Ancestor => format!(
            "SELECT n.id, {value} \
             FROM nodes n \
             JOIN nodes r INDEXED BY idx_nodes_source_element_doc_order \
                 ON r.source_file_id = n.source_file_id \
                AND r.element_name IN ({names}) \
                AND r.doc_order < n.doc_order AND r.subtree_end >= n.doc_order \
             {value_join}\
             WHERE n.id IN ({nodes}){value_filter} \
             ORDER BY n.id, r.doc_order"
        ),
    }
}

/// The spellings the IR stores for each of `wanted`, matched
/// case-insensitively and returned sorted.
///
/// Callers compare with `=` so the element-name indexes serve the
/// lookup. Both sides fold with `to_ascii_lowercase`, matching SQLite's
/// `lower()`: neither folds non-ASCII, so a name differing only in
/// non-ASCII case is as unmatched here as it was in SQL.
///
/// Sorted because `xml_id_values` returns its rows in the order it
/// visits spellings, and index-walk order is not a contract.
pub fn element_name_spellings(conn: &impl crate::Reads, wanted: &[&str]) -> Result<Vec<String>, IrError> {
    let conn = crate::handle::conn(conn);
    let wanted: std::collections::BTreeSet<String> = wanted.iter().map(|n| n.to_ascii_lowercase()).collect();
    let mut stmt = conn.prepare("SELECT DISTINCT element_name FROM nodes WHERE element_name IS NOT NULL")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let stored = row?;
        if wanted.contains(&stored.to_ascii_lowercase()) {
            out.push(stored);
        }
    }
    out.sort();
    Ok(out)
}

/// `IN (?, ?, …)` placeholders for `n` bound values.
pub fn name_placeholders(n: usize) -> String {
    std::iter::repeat_n("?", n).collect::<Vec<_>>().join(",")
}

/// The element's own observed attributes — TEI XML attributes plus the
/// projected `datei-behaviour-*` / `datei-level-*` marker classes. Does NOT
/// include propagated `data-ms-*` options (see
/// [`list_attributes_for_element_in_view`]). Split out so the `ms-*`
/// projection can read a milestone's own attrs without recursing.
fn element_own_attrs(conn: &Connection, view_id: ViewId, element_name: &str) -> Result<Vec<(String, String)>, IrError> {
    use std::collections::BTreeSet;

    // Callers name the element case-insensitively. The XML DOM preserves
    // original casing (e.g. root `<TEI>`, `<persName>`) per the
    // "Preservation of the XML DOM" rule in CLAUDE.md, while every
    // downstream consumer (CSS pipeline, custom-element tag names,
    // `view_edited_styles.element`) works in lowercase — the Elements
    // tab passes lowercase slugs straight from its URLs, so `persname`
    // has to find `persName` nodes.
    //
    // Resolved here rather than with `lower(n.element_name)` in the
    // predicate: wrapping the indexed column stops
    // Compared with `=` so `idx_nodes_source_element_name` serves the
    // lookup.
    let spellings = element_name_spellings(conn, &[element_name])?;
    if spellings.is_empty() {
        // An empty `IN ()` is not valid SQL.
        return Ok(Vec::new());
    }
    let names = name_placeholders(spellings.len());
    let binds = |view: i64| -> Vec<Box<dyn rusqlite::ToSql>> {
        let mut v: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(view)];
        for s in &spellings {
            v.push(Box::new(s.clone()));
        }
        v
    };
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();

    // Source 1: TEI XML attributes.
    {
        let sql = format!(
            "SELECT DISTINCT a.name, a.value \
             FROM attributes a \
             JOIN nodes n        ON n.id = a.node_id \
             JOIN view_files vf  ON vf.source_file_id = n.source_file_id \
             WHERE vf.view_id = ? \
               AND vf.kind = 'tei' \
               AND n.kind = 'element' \
               AND n.element_name IN ({names})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let held = binds(view_id.0);
        let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
        let rows = stmt.query_map(refs.as_slice(), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            pairs.insert(row?);
        }
    }

    // Source 2: projected marker classes on nodes of this element.
    // The renderer strips these prefixes off the `class=""` list and
    // emits them as `data-…` attributes instead; the variant picker
    // must therefore surface them by the projected data-attribute name
    // (without the `data-` prefix — the JS `composeSelector` prepends
    // it when building `[data-{attr}="{value}"]`).
    {
        let sql = format!(
            "SELECT DISTINCT m.class_name \
             FROM node_marker_classes m \
             JOIN nodes n        ON n.id = m.node_id \
             JOIN view_files vf  ON vf.source_file_id = n.source_file_id \
             WHERE vf.view_id = ? \
               AND vf.kind = 'tei' \
               AND n.kind = 'element' \
               AND n.element_name IN ({names}) \
               AND ( m.class_name LIKE '{behaviour_like}' \
                  OR m.class_name LIKE '{level_like}' )",
            behaviour_like = like_prefix(BEHAVIOUR_PREFIX),
            level_like = like_prefix(LEVEL_PREFIX),
        );
        let mut stmt = conn.prepare(&sql)?;
        let held = binds(view_id.0);
        let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
        let rows = stmt.query_map(refs.as_slice(), |r| r.get::<_, String>(0))?;
        for row in rows {
            let class_name = row?;
            if let Some(rest) = class_name.strip_prefix(BEHAVIOUR_PREFIX) {
                pairs.insert(("behaviour".to_string(), rest.to_string()));
            } else if let Some(rest) = class_name.strip_prefix(LEVEL_PREFIX) {
                pairs.insert(("pb-level".to_string(), rest.to_string()));
            }
            // Any other prefix is silently ignored — the SQL LIKE
            // above already filters them out; this branch exists only
            // for defensive symmetry with the renderer's projection.
        }
    }

    Ok(pairs.into_iter().collect())
}

/// `(kind, ms_attr, value)` options for propagated milestone attributes,
/// for the Elements-tab variant picker. For every milestone
/// kind whose effective propagation mode is not `none`, project that
/// kind's own observed attributes into the `ms-{kind}-{attr}` shape the
/// renderer stamps onto following content. `<milestone>` expands per
/// `@unit`; when the kind is `some`, only the enabled attrs are offered.
///
/// `ms_attr` is normalised (lowercase, `:`→`-`) to match the emitted
/// attribute name (e.g. `xml:id` → `xml-id`).
fn propagated_ms_attr_options(conn: &Connection, view_id: ViewId) -> Result<Vec<(String, String, String)>, IrError> {
    use crate::config::PropagationMode;

    let mut out: Vec<(String, String, String)> = Vec::new();
    for row in milestone_tab_rows(conn, view_id)? {
        if row.mode == PropagationMode::None {
            continue;
        }
        // The kind's own observed attribute (name, value) pairs — from
        // the bare element (`element_own_attrs`, no recursion), plus
        // `xml:id` which lives in `nodes.xml_id`.
        let mut own = element_own_attrs(conn, view_id, &row.element_name)?;
        for (name, value) in xml_id_values(conn, view_id, &row.element_name)? {
            own.push((name, value));
        }
        for (name, value) in own {
            // `some` restricts to the enabled raw attribute names.
            if row.mode == PropagationMode::Some && !row.enabled_attrs.iter().any(|a| a == &name) {
                continue;
            }
            let ms_attr = name.to_lowercase().replace(':', "-");
            out.push((row.kind.clone(), ms_attr, value));
        }
    }
    Ok(out)
}

/// `("xml:id", value)` pairs for every `xml:id` observed on
/// `element_name` in the view (stored in `nodes.xml_id`, not the
/// `attributes` table). Raw name `xml:id` so `some`-mode filtering (which
/// matches raw names) works; the caller normalises to `xml-id`.
fn xml_id_values(conn: &Connection, view_id: ViewId, element_name: &str) -> Result<Vec<(String, String)>, IrError> {
    let spellings = element_name_spellings(conn, &[element_name])?;
    if spellings.is_empty() {
        // An empty `IN ()` is not valid SQL.
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT DISTINCT n.xml_id \
         FROM nodes n \
         JOIN view_files vf ON vf.source_file_id = n.source_file_id \
         WHERE vf.view_id = ? AND vf.kind = 'tei' \
           AND n.kind = 'element' AND n.element_name IN ({}) \
           AND n.xml_id IS NOT NULL \
         ORDER BY n.xml_id",
        name_placeholders(spellings.len())
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut held: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(view_id.0)];
    for s in &spellings {
        held.push(Box::new(s.clone()));
    }
    let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
    let rows = stmt
        .query_map(refs.as_slice(), |r| Ok(("xml:id".to_string(), r.get::<_, String>(0)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Return the sorted union of attribute names observed on any
/// milestone element in the view's bound TEI files.
///
/// Batched replacement for the `view_config_handler` loop that
/// called [`list_attributes_for_element_in_view`] once per milestone
/// element (an N+1 pattern over M milestone names). This function
/// issues two SQL statements total — one for XML attributes and one
/// for the projected `datei-behaviour-*` / `datei-level-*` marker
/// classes — regardless of how many milestones the view has.
///
/// Milestone-ness is decided in Rust via
/// `crate::tei::elements::get_element_def(..).is_milestone` because
/// the TEI-P5 element registry is compiled in, not stored in
/// SQLite. The SQL query returns `(element_name, attr_name)` pairs
/// for every element in the view's bound TEI files; the Rust filter
/// then keeps only pairs whose element is a milestone and folds
/// them into a `BTreeSet<String>` for stable ordering.
pub fn list_milestone_attrs_for_view(conn: &Connection, view_id: ViewId) -> Result<Vec<String>, IrError> {
    use std::collections::BTreeSet;

    let mut names: BTreeSet<String> = BTreeSet::new();

    // Source 1: XML attributes on element nodes in the view's bound
    // TEI files. Distinct `(element_name, attr_name)` pairs so the
    // Rust-side milestone filter has element context.
    {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT n.element_name, a.name \
             FROM attributes a \
             JOIN nodes n        ON n.id = a.node_id \
             JOIN view_files vf  ON vf.source_file_id = n.source_file_id \
             WHERE vf.view_id = ?1 \
               AND vf.kind = 'tei' \
               AND n.kind = 'element' \
               AND n.element_name IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![view_id.0], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (element, attr) = row?;
            if crate::tei::elements::get_element_def(&element)
                .map(|d| d.is_milestone)
                .unwrap_or(false)
            {
                names.insert(attr);
            }
        }
    }

    // Source 2: projected marker classes on element nodes. Mirrors
    // `list_attributes_for_element_in_view` (projects `datei-behaviour-*`
    // and `datei-level-*` prefixes onto `data-behaviour` / `data-pb-level`).
    {
        let sql = format!(
            "SELECT DISTINCT n.element_name, m.class_name \
             FROM node_marker_classes m \
             JOIN nodes n        ON n.id = m.node_id \
             JOIN view_files vf  ON vf.source_file_id = n.source_file_id \
             WHERE vf.view_id = ?1 \
               AND vf.kind = 'tei' \
               AND n.kind = 'element' \
               AND n.element_name IS NOT NULL \
               AND ( m.class_name LIKE '{behaviour_like}' \
                  OR m.class_name LIKE '{level_like}' )",
            behaviour_like = like_prefix(BEHAVIOUR_PREFIX),
            level_like = like_prefix(LEVEL_PREFIX),
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![view_id.0], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (element, class_name) = row?;
            if !crate::tei::elements::get_element_def(&element)
                .map(|d| d.is_milestone)
                .unwrap_or(false)
            {
                continue;
            }
            if class_name.starts_with(BEHAVIOUR_PREFIX) {
                names.insert("behaviour".to_string());
            } else if class_name.starts_with(LEVEL_PREFIX) {
                names.insert("pb-level".to_string());
            }
        }
    }

    Ok(names.into_iter().collect())
}

/// The distinct `datei-no-{attr}` marker classes stamped on this
/// element's nodes across the view's bound TEI files, sorted and
/// deduplicated. Drives the variant-add marker-class picker.
///
/// Read straight from `node_marker_classes` (stamped at load), so it
/// needs no ODD: the picker offers the marker classes the loaded
/// corpus actually carries. Scoped and spelling-resolved exactly like
/// [`list_attributes_for_element_in_view`] so the element-name index
/// serves the lookup.
pub fn list_no_markers_for_element_in_view(
    conn: &Connection,
    view_id: ViewId,
    element_name: &str,
) -> Result<Vec<String>, IrError> {
    let spellings = element_name_spellings(conn, &[element_name])?;
    if spellings.is_empty() {
        // An empty `IN ()` is not valid SQL.
        return Ok(Vec::new());
    }
    let names = name_placeholders(spellings.len());
    let sql = format!(
        "SELECT DISTINCT m.class_name \
         FROM node_marker_classes m \
         JOIN nodes n        ON n.id = m.node_id \
         JOIN view_files vf  ON vf.source_file_id = n.source_file_id \
         WHERE vf.view_id = ? \
           AND vf.kind = 'tei' \
           AND n.kind = 'element' \
           AND n.element_name IN ({names}) \
           AND m.class_name LIKE '{no_like}'",
        no_like = like_prefix(NO_PREFIX),
    );
    let mut held: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(view_id.0)];
    for s in &spellings {
        held.push(Box::new(s.clone()));
    }
    let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
    let mut stmt = conn.prepare(&sql)?;
    let mut out: Vec<String> = stmt
        .query_map(refs.as_slice(), |r| r.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    out.sort();
    out.dedup();
    Ok(out)
}

/// Minimal node row for the renderer: `kind`, `element_name`,
/// `xml_id`, `text_value`, `namespace`, plus the `doc_order` invariants
/// needed to walk the subtree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderNode {
    pub id: NodeId,
    pub doc_order: i64,
    pub subtree_end: i64,
    pub kind: NodeKind,
    pub element_name: Option<String>,
    pub xml_id: Option<String>,
    pub text_value: Option<String>,
    /// Element namespace URI from `nodes.namespace`.
    /// `None` for TEI-default-namespace elements and text nodes.
    pub namespace: Option<String>,
    /// `nodes.durable_id` — set for every element row, `None` for text.
    pub durable_id: Option<String>,
    /// The gap before this node (`nodes.ws_before`).
    pub ws_before: Gap,
    /// The gap before this element's end tag (`nodes.ws_trailing`).
    pub ws_trailing: Gap,
}

/// Conservative `IN (...)` chunk size for bulk loads.
///
/// SQLite's `SQLITE_MAX_VARIABLE_NUMBER` defaults to 32766 in modern
/// builds but was 999 in older ones; 900 is below both.
pub(crate) const IN_CLAUSE_CHUNK: usize = 900;

/// The `nodes` columns [`render_node_from_row`] reads, in its order.
const RENDER_NODE_COLS: &str = "id, doc_order, subtree_end, kind, element_name, xml_id, \
     text_value, namespace, durable_id, ws_before, ws_trailing";

/// A [`RenderNode`] from a row selecting [`RENDER_NODE_COLS`].
fn render_node_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RenderNode> {
    let kind_str: String = r.get(3)?;
    let kind = match kind_str.as_str() {
        "element" => NodeKind::Element,
        "text" => NodeKind::Text,
        other => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                3,
                rusqlite::types::Type::Text,
                format!("unknown nodes.kind: {other}").into(),
            ))
        }
    };
    Ok(RenderNode {
        id: NodeId(r.get(0)?),
        doc_order: r.get(1)?,
        subtree_end: r.get(2)?,
        kind,
        element_name: r.get(4)?,
        xml_id: r.get(5)?,
        text_value: r.get(6)?,
        namespace: r.get(7)?,
        durable_id: r.get(8)?,
        ws_before: crate::ir::types::get_gap(r, 9)?,
        ws_trailing: crate::ir::types::get_gap(r, 10)?,
    })
}

/// Fetch one node by id.
///
/// Free function over `&Connection`.
/// [`IrDb::fetch_node`] is a thin `&self` wrapper.
pub fn fetch_node(conn: &impl crate::Reads, id: NodeId) -> Result<RenderNode, IrError> {
    let conn = crate::handle::conn(conn);
    let row = conn.query_row(
        &format!("SELECT {RENDER_NODE_COLS} FROM nodes WHERE id = ?1"),
        params![id.0],
        render_node_from_row,
    )?;
    Ok(row)
}

/// Fetch `nodes.source_file_id` for a single node id.
/// [`RenderNode`] omits this column deliberately (renders don't
/// need it), so callers that need to compare two nodes' source
/// files go through this helper.
pub fn fetch_source_file_id(conn: &impl crate::Reads, id: NodeId) -> Result<i64, IrError> {
    let conn = crate::handle::conn(conn);
    let sf: i64 = conn.query_row("SELECT source_file_id FROM nodes WHERE id = ?1", params![id.0], |r| r.get(0))?;
    Ok(sf)
}

/// Fetch every node in the inclusive `doc_order` range
/// `[root.doc_order .. doc_order_end]` belonging to the same
/// `source_file_id` as `root`. Rows are sorted by `doc_order`
/// ascending — the order the renderer emits events in.
///
/// Feeds the full-range path of `render_unit_range` (caller passes the unit's `doc_order_end`;
/// `render_subtree` passes `root.subtree_end`).
pub fn fetch_range_nodes(conn: &Connection, root_id: NodeId, doc_order_end: i64) -> Result<Vec<RenderNode>, IrError> {
    // First fetch the root to learn its source_file_id and doc_order.
    let (sf, root_doc_order): (i64, i64) = conn.query_row(
        "SELECT source_file_id, doc_order FROM nodes WHERE id = ?1",
        params![root_id.0],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;

    let mut stmt = conn.prepare(&format!(
        "SELECT {RENDER_NODE_COLS} \
         FROM nodes \
         WHERE source_file_id = ?1 \
           AND doc_order BETWEEN ?2 AND ?3 \
         ORDER BY doc_order ASC"
    ))?;
    let rows = stmt
        .query_map(params![sf, root_doc_order, doc_order_end], render_node_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The `doc_order` of the last leaf of file `?1` in `[?2, ?3]`. Pinned to
/// `idx_nodes_source_doc_order`, read backwards from `?3`.
pub const LAST_LEAF_SQL: &str = "\
    SELECT doc_order FROM nodes INDEXED BY idx_nodes_source_doc_order \
     WHERE source_file_id = ?1 AND doc_order BETWEEN ?2 AND ?3 \
       AND subtree_end = doc_order \
     ORDER BY doc_order DESC LIMIT 1";

/// The node of file `?1` at `doc_order` `?2`.
pub static NODE_AT_SQL: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "SELECT {RENDER_NODE_COLS} FROM nodes INDEXED BY idx_nodes_source_doc_order \
         WHERE source_file_id = ?1 AND doc_order = ?2"
    )
});

/// The children of `n` parents of file `?1` within `[?2, ?3]`; the parent
/// ids bind from `?4`. Pinned to `idx_nodes_parent_ord`: the `doc_order`
/// bound alone would let the planner scan the whole range.
pub fn children_in_range_sql(n: usize) -> String {
    let placeholders = (4..4 + n).map(|i| format!("?{i}")).collect::<Vec<_>>();
    format!(
        "SELECT {RENDER_NODE_COLS} FROM nodes INDEXED BY idx_nodes_parent_ord \
         WHERE parent_id IN ({}) AND source_file_id = ?1 AND doc_order BETWEEN ?2 AND ?3",
        placeholders.join(",")
    )
}

/// The elements of file `?1` in `[?2, ?3]`, counted by stored name. Pinned
/// to `idx_nodes_source_doc_order`; `element_name IS NOT NULL` stands for
/// `kind = 'element'`, which would defeat that index.
pub const COUNT_ELEMENTS_SQL: &str = "\
    SELECT element_name, COUNT(*) FROM nodes INDEXED BY idx_nodes_source_doc_order \
     WHERE source_file_id = ?1 AND doc_order BETWEEN ?2 AND ?3 \
       AND element_name IS NOT NULL \
     GROUP BY element_name";

/// The rows of a range the renderer walks under a kept set; see
/// [`fetch_kept_range_nodes`].
pub struct KeptRangeNodes {
    /// Sorted by `doc_order`.
    pub nodes: Vec<RenderNode>,
    pub source_file_id: SourceFileId,
}

/// The nodes of `[range_start.doc_order .. range_end]` that no element
/// outside `keep` encloses: the range start and its following siblings and
/// those of its ancestors, and the children of every such element in
/// `keep`. A node is present (see [`crate::ir::presence`]) when it lies at
/// or before the range's last leaf; `None` when the range holds no leaf.
/// One lookup per top-level node and one query per level of kept elements,
/// pinned to the indexes above; rows below an element outside `keep` are
/// never read.
pub fn fetch_kept_range_nodes(
    conn: &Connection,
    range_start: NodeId,
    range_end: i64,
    keep: &HashSet<NodeId>,
) -> Result<Option<KeptRangeNodes>, IrError> {
    let (sf, start): (i64, i64) = conn.query_row(
        "SELECT source_file_id, doc_order FROM nodes WHERE id = ?1",
        params![range_start.0],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let Some(last_leaf) = conn
        .prepare_cached(LAST_LEAF_SQL)?
        .query_row(params![sf, start, range_end], |r| r.get::<_, i64>(0))
        .optional()?
    else {
        return Ok(None);
    };

    // The node after a top-level node's subtree is the next top-level one:
    // its parent encloses the range start.
    let mut nodes = Vec::new();
    let mut node_at = conn.prepare_cached(&NODE_AT_SQL)?;
    let mut at = start;
    while at <= last_leaf {
        let n = node_at.query_row(params![sf, at], render_node_from_row)?;
        at = n.subtree_end + 1;
        nodes.push(n);
    }

    let kept_elements = |level: &[RenderNode]| -> Vec<i64> {
        level
            .iter()
            .filter(|n| n.kind == NodeKind::Element && keep.contains(&n.id))
            .map(|n| n.id.0)
            .collect()
    };
    let mut parents = kept_elements(&nodes);
    while !parents.is_empty() {
        let mut level = Vec::new();
        for batch in parents.chunks(IN_CLAUSE_CHUNK) {
            let mut stmt = conn.prepare(&children_in_range_sql(batch.len()))?;
            let bounds = [sf, start, last_leaf];
            let params: Vec<&dyn rusqlite::ToSql> =
                bounds.iter().chain(batch).map(|v| v as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(params.as_slice(), render_node_from_row)?;
            for row in rows {
                level.push(row?);
            }
        }
        parents = kept_elements(&level);
        nodes.extend(level);
    }
    nodes.sort_by_key(|n| n.doc_order);
    Ok(Some(KeptRangeNodes { nodes, source_file_id: SourceFileId(sf) }))
}

/// For each inclusive `doc_order` interval of file `sf`, the number of its
/// elements by stored element name.
pub fn count_elements_by_name(
    conn: &Connection,
    sf: SourceFileId,
    intervals: &[(i64, i64)],
) -> Result<Vec<HashMap<String, u32>>, IrError> {
    let mut stmt = conn.prepare_cached(COUNT_ELEMENTS_SQL)?;
    intervals
        .iter()
        .map(|(lo, hi)| {
            stmt.query_map(params![sf.0, lo, hi], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<HashMap<String, u32>, _>>()
                .map_err(IrError::from)
        })
        .collect()
}

/// Walks `parent_id` from `node` up to the file root and returns the
/// element ancestors **top-down**, excluding `node` itself.
///
/// Used by the render path for milestone chunks: the
/// renderer emits an `Open` event for every ancestor before the
/// chunk's body so the resulting HTML fragment is well-formed.
pub fn ancestor_chain(conn: &Connection, node: NodeId) -> Result<Vec<RenderNode>, IrError> {
    let mut chain: Vec<RenderNode> = Vec::new();
    let mut current: Option<i64> =
        conn.query_row("SELECT parent_id FROM nodes WHERE id = ?1", params![node.0], |r| {
            r.get::<_, Option<i64>>(0)
        })?;
    while let Some(pid) = current {
        let parent = fetch_node(conn, NodeId(pid))?;
        current = conn.query_row("SELECT parent_id FROM nodes WHERE id = ?1", params![pid], |r| {
            r.get::<_, Option<i64>>(0)
        })?;
        chain.push(parent);
    }
    chain.reverse();
    Ok(chain)
}

/// Fetch every `attributes` row for the given node ids. Result is
/// keyed by `node_id` and each inner `Vec<AttrRow>` preserves the
/// stored attribute order (no `ORDER BY` clause — relies on
/// SQLite's stable insertion order via the table's PK).
///
/// Chunks the `IN (...)` clause at 900 ids per query.
pub fn fetch_attributes_bulk(
    conn: &impl crate::Reads,
    node_ids: &[NodeId],
) -> Result<std::collections::HashMap<NodeId, Vec<AttrRow>>, IrError> {
    let conn = crate::handle::conn(conn);
    use std::collections::HashMap;
    let mut out: HashMap<NodeId, Vec<AttrRow>> = HashMap::new();
    if node_ids.is_empty() {
        return Ok(out);
    }
    for chunk in node_ids.chunks(IN_CLAUSE_CHUNK) {
        // Build "?,?,?…" placeholder list of length chunk.len().
        let placeholders = std::iter::repeat_n("?", chunk.len()).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT node_id, name, value FROM attributes \
             WHERE node_id IN ({placeholders})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::ToSql> = chunk.iter().map(|n| &n.0 as &dyn rusqlite::ToSql).collect();
        let rows = stmt
            .query_map(params.as_slice(), |r| {
                Ok(AttrRow {
                    node_id: NodeId(r.get(0)?),
                    name: r.get(1)?,
                    value: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for a in rows {
            out.entry(a.node_id).or_default().push(a);
        }
    }
    Ok(out)
}

/// Bulk-fetch the `datei-no-{attr}` marker classes stamped on each
/// node at load time.
///
/// Mirrors [`fetch_attributes_bulk`] in shape and chunking
/// strategy. Nodes with no markers are absent from the returned
/// map (the renderer's loop treats absent and empty equivalently).
///
/// This is the renderer's ONLY entry point to `node_marker_classes`
/// during render — no per-node queries in the emit loop. See
/// `src/ir/node_marker_classes.rs::read_markers_bulk` for the
/// underlying SQL.
pub fn fetch_marker_classes_bulk(
    conn: &impl crate::Reads,
    node_ids: &[NodeId],
) -> Result<std::collections::HashMap<NodeId, Vec<String>>, IrError> {
    let conn = crate::handle::conn(conn);
    super::node_marker_classes::read_markers_bulk(conn, node_ids)
}

/// Where one pointer token leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefTarget {
    /// The node the token resolved to.
    Node(NodeId),
    /// The URL of a token load records as external.
    External(String),
    /// A token that resolved to nothing.
    Unresolved,
}

/// Every pointer token of each source, by attribute and then in its
/// position within the attribute. A source with no token is absent.
pub fn ref_targets_bulk(
    conn: &impl crate::Reads,
    sources: &[NodeId],
) -> Result<HashMap<NodeId, Vec<RefTarget>>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out: HashMap<NodeId, Vec<RefTarget>> = HashMap::new();
    for batch in sources.chunks(IN_CLAUSE_CHUNK) {
        let sql = format!(
            "SELECT source_node_id, target_node_id, target_unresolved, target_external_path \
             FROM ref_edges WHERE source_node_id IN ({}) \
             ORDER BY source_node_id, attr_name, position",
            name_placeholders(batch.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(batch.iter().map(|n| n.0)), |r| {
            let source = NodeId(r.get(0)?);
            let node: Option<i64> = r.get(1)?;
            let unresolved: bool = r.get(2)?;
            let url: Option<String> = r.get(3)?;
            let target = match (unresolved, node, url) {
                (false, Some(node), _) => RefTarget::Node(NodeId(node)),
                (false, None, Some(url)) => RefTarget::External(url),
                _ => RefTarget::Unresolved,
            };
            Ok((source, target))
        })?;
        for row in rows {
            let (source, target) = row?;
            out.entry(source).or_default().push(target);
        }
    }
    Ok(out)
}

/// The sources of the resolved pointer tokens into each of `targets`, each
/// once, by node id. A target no token resolves to is absent.
pub fn ref_sources_bulk(conn: &impl crate::Reads, targets: &[NodeId]) -> Result<HashMap<NodeId, Vec<NodeId>>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for batch in targets.chunks(IN_CLAUSE_CHUNK) {
        let sql = format!(
            "SELECT DISTINCT target_node_id, source_node_id FROM ref_edges \
             WHERE target_node_id IN ({}) AND target_unresolved = 0 \
             ORDER BY target_node_id, source_node_id",
            name_placeholders(batch.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(batch.iter().map(|n| n.0)), |r| {
            Ok((NodeId(r.get(0)?), NodeId(r.get(1)?)))
        })?;
        for row in rows {
            let (target, source) = row?;
            out.entry(target).or_default().push(source);
        }
    }
    Ok(out)
}

/// One target that resolved to nothing, with its source element: an
/// unresolved pointer token ([`unresolved_tokens_in_files`]), or the
/// `xml:id` an `id_rule` names that no element of the source's file
/// carries ([`unnamed_rule_targets`]).
#[derive(Debug, Clone)]
pub struct UnresolvedTarget {
    pub source: ElementRow,
    pub durable_id: String,
    /// The `original_path` of the source element's file.
    pub source_path: String,
    /// The source element's position in its file.
    pub doc_order: i64,
    /// The token's attribute; empty for an `id_rule` target.
    pub attr_name: String,
    /// The token as written, or the `xml:id` the rule names.
    pub raw_target: String,
    /// The reason resolution recorded, or [`RULE_NAMES_NO_NODE`].
    pub reason: String,
}

/// The reason of an [`UnresolvedTarget`] whose `id_rule` names an `xml:id`
/// no element of the source's file carries.
pub const RULE_NAMES_NO_NODE: &str = "rule_names_no_node";

/// Every unresolved pointer token of the elements of `files`, by file path,
/// then in document order, then by attribute and position. The
/// configurator's diagnostics panel reads its own selection of these
/// edges ([`super::db::IrDb::list_unresolved_refs_for_view`]).
pub fn unresolved_tokens_in_files(
    conn: &impl crate::Reads,
    files: &[SourceFileId],
) -> Result<Vec<UnresolvedTarget>, IrError> {
    let conn = crate::handle::conn(conn);
    // The position beside each token, for the order across batches.
    let mut out: Vec<(i64, UnresolvedTarget)> = Vec::new();
    for batch in files.chunks(IN_CLAUSE_CHUNK) {
        let sql = format!(
            "SELECT n.id, n.element_name, n.xml_id, n.durable_id, s.original_path, \
                    re.attr_name, re.target_external_path, re.unresolved_reason, \
                    n.doc_order, re.position \
             FROM ref_edges re \
             JOIN nodes n ON n.id = re.source_node_id \
             JOIN source_files s ON s.id = n.source_file_id \
             WHERE n.source_file_id IN ({}) AND re.target_unresolved = 1",
            name_placeholders(batch.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(batch.iter().map(|f| f.0)), |r| {
            Ok((
                r.get(9)?,
                UnresolvedTarget {
                    source: element_row(r)?,
                    durable_id: r.get(3)?,
                    source_path: r.get(4)?,
                    doc_order: r.get(8)?,
                    attr_name: r.get(5)?,
                    raw_target: r.get(6)?,
                    reason: r.get(7)?,
                },
            ))
        })?;
        for row in rows {
            out.push(row?);
        }
    }
    out.sort_by(|(a_pos, a), (b_pos, b)| {
        (&a.source_path, a.doc_order, &a.attr_name, a_pos).cmp(&(&b.source_path, b.doc_order, &b.attr_name, b_pos))
    });
    Ok(out.into_iter().map(|(_, token)| token).collect())
}

/// The [`UnresolvedTarget`] of each `(element, xml:id)` pair, the `xml:id`
/// being one an `id_rule` names and no element of the element's file
/// carries, in `pairs`' order.
pub fn unnamed_rule_targets(
    conn: &impl crate::Reads,
    pairs: Vec<(ElementRow, String)>,
) -> Result<Vec<UnresolvedTarget>, IrError> {
    let conn = crate::handle::conn(conn);
    let nodes: Vec<NodeId> = pairs.iter().map(|(e, _)| e.node_id).collect();
    let mut places: HashMap<NodeId, (String, String, i64)> = HashMap::new();
    for batch in nodes.chunks(IN_CLAUSE_CHUNK) {
        let sql = format!(
            "SELECT n.id, n.durable_id, s.original_path, n.doc_order \
             FROM nodes n JOIN source_files s ON s.id = n.source_file_id \
             WHERE n.id IN ({})",
            name_placeholders(batch.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(batch.iter().map(|n| n.0)), |r| {
            Ok((NodeId(r.get(0)?), (r.get(1)?, r.get(2)?, r.get(3)?)))
        })?;
        for row in rows {
            let (node, place) = row?;
            places.insert(node, place);
        }
    }
    Ok(pairs
        .into_iter()
        .map(|(source, named)| {
            let (durable_id, source_path, doc_order) =
                places.remove(&source.node_id).expect("every listed element has a file");
            UnresolvedTarget {
                source,
                durable_id,
                source_path,
                doc_order,
                attr_name: String::new(),
                raw_target: named,
                reason: RULE_NAMES_NO_NODE.to_string(),
            }
        })
        .collect())
}

/// An element: its node, name as loaded and `xml:id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementRow {
    pub node_id: NodeId,
    pub name: String,
    pub xml_id: Option<String>,
}

/// The elements among `nodes`, by node id.
pub fn elements_bulk(conn: &impl crate::Reads, nodes: &[NodeId]) -> Result<Vec<ElementRow>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out = Vec::new();
    for batch in nodes.chunks(IN_CLAUSE_CHUNK) {
        let sql = format!(
            "SELECT id, element_name, xml_id FROM nodes \
             WHERE id IN ({}) AND element_name IS NOT NULL",
            name_placeholders(batch.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(batch.iter().map(|n| n.0)), element_row)?;
        for row in rows {
            out.push(row?);
        }
    }
    out.sort_unstable_by_key(|e| e.node_id.0);
    Ok(out)
}

/// The root element of every source file.
pub fn file_roots(conn: &impl crate::Reads) -> Result<HashSet<NodeId>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare_cached("SELECT id FROM nodes WHERE parent_id IS NULL")?;
    let rows = stmt.query_map([], |r| Ok(NodeId(r.get(0)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The elements of `files` named one of `names` that carry an `xml:id`, by
/// node id. `names` are stored spellings ([`element_name_spellings`]),
/// fewer than `IN_CLAUSE_CHUNK`.
pub fn elements_with_xml_id_in_files(
    conn: &impl crate::Reads,
    files: &[SourceFileId],
    names: &[&str],
) -> Result<Vec<ElementRow>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out = Vec::new();
    for batch in files.chunks(IN_CLAUSE_CHUNK - names.len()) {
        let sql = format!(
            "SELECT id, element_name, xml_id FROM nodes \
             WHERE source_file_id IN ({}) AND xml_id IS NOT NULL \
             AND element_name IN ({})",
            name_placeholders(batch.len()),
            name_placeholders(names.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let params = batch
            .iter()
            .map(|f| rusqlite::types::Value::Integer(f.0))
            .chain(names.iter().map(|n| rusqlite::types::Value::Text(n.to_string())));
        let rows = stmt.query_map(rusqlite::params_from_iter(params), element_row)?;
        for row in rows {
            out.push(row?);
        }
    }
    out.sort_unstable_by_key(|e| e.node_id.0);
    Ok(out)
}

/// The elements of `files` named one of `names` whose `xml:id` is one of
/// `xml_ids`, by node id, read through the per-file `xml:id` index.
/// `names` are stored spellings ([`element_name_spellings`]), fewer than
/// `IN_CLAUSE_CHUNK / 3`; `files` and `xml_ids` are chunked.
pub fn elements_with_xml_ids_in_files(
    conn: &impl crate::Reads,
    files: &[SourceFileId],
    xml_ids: &[String],
    names: &[&str],
) -> Result<Vec<ElementRow>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out = Vec::new();
    let file_chunk = IN_CLAUSE_CHUNK / 3;
    let id_chunk = (IN_CLAUSE_CHUNK - file_chunk).saturating_sub(names.len()).max(1);
    for file_batch in files.chunks(file_chunk) {
        for id_batch in xml_ids.chunks(id_chunk) {
            let sql = elements_with_xml_ids_sql(file_batch.len(), id_batch.len(), names.len());
            let mut stmt = conn.prepare(&sql)?;
            let params = file_batch
                .iter()
                .map(|f| rusqlite::types::Value::Integer(f.0))
                .chain(id_batch.iter().map(|i| rusqlite::types::Value::Text(i.clone())))
                .chain(names.iter().map(|n| rusqlite::types::Value::Text(n.to_string())));
            let rows = stmt.query_map(rusqlite::params_from_iter(params), element_row)?;
            for row in rows {
                out.push(row?);
            }
        }
    }
    out.sort_unstable_by_key(|e| e.node_id.0);
    Ok(out)
}

pub fn elements_with_xml_ids_sql(files: usize, xml_ids: usize, names: usize) -> String {
    format!(
        "SELECT id, element_name, xml_id FROM nodes INDEXED BY idx_nodes_xmlid_per_file \
         WHERE source_file_id IN ({}) AND xml_id IN ({}) AND xml_id IS NOT NULL \
         AND element_name IN ({})",
        name_placeholders(files),
        name_placeholders(xml_ids),
        name_placeholders(names)
    )
}

fn element_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ElementRow> {
    Ok(ElementRow {
        node_id: NodeId(r.get(0)?),
        name: r.get(1)?,
        xml_id: r.get(2)?,
    })
}

/// For each `(node, xml:id)` pair, keyed by it, the node of that `xml:id`
/// in the same source file as `node` — on a duplicated id, its first
/// occurrence, as pointers resolve; absent when none exists.
pub fn nodes_by_xml_id_in_file_of(
    conn: &impl crate::Reads,
    wanted: &[(NodeId, String)],
) -> Result<HashMap<(NodeId, String), NodeId>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out = HashMap::new();
    for batch in wanted.chunks(400) {
        let sql = format!(
            "WITH want(src, xid) AS (VALUES {}) \
             SELECT want.src, want.xid, t.id FROM want \
             JOIN nodes s ON s.id = want.src \
             JOIN nodes t ON t.source_file_id = s.source_file_id \
                 AND t.xml_id = want.xid AND t.xml_id_collision = 0",
            vec!["(?,?)"; batch.len()].join(",")
        );
        let mut stmt = conn.prepare(&sql)?;
        let params = batch
            .iter()
            .flat_map(|(node, xid)| {
                [
                    rusqlite::types::Value::Integer(node.0),
                    rusqlite::types::Value::Text(xid.clone()),
                ]
            })
            .collect::<Vec<_>>();
        let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
            Ok(((NodeId(r.get(0)?), r.get(1)?), NodeId(r.get(2)?)))
        })?;
        for row in rows {
            let (pair, target) = row?;
            out.insert(pair, target);
        }
    }
    Ok(out)
}

/// The durable id of each of `nodes` that has one.
pub fn durable_ids_bulk(conn: &impl crate::Reads, nodes: &[NodeId]) -> Result<HashMap<NodeId, String>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out = HashMap::new();
    for batch in nodes.chunks(IN_CLAUSE_CHUNK) {
        let sql = format!(
            "SELECT id, durable_id FROM nodes WHERE id IN ({}) AND durable_id IS NOT NULL",
            name_placeholders(batch.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(batch.iter().map(|n| n.0)), |r| {
            Ok((NodeId(r.get(0)?), r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (node, durable_id) = row?;
            out.insert(node, durable_id);
        }
    }
    Ok(out)
}

impl IrDb {
    /// Thin `&self` wrapper over [`list_element_chunks`].
    pub fn list_element_chunks(
        &self,
        view_id: ViewId,
        element: &str,
        attr: Option<&str>,
        value: Option<&str>,
        section: SectionFilter,
        limit: usize,
    ) -> Result<(Vec<ElementChunkHit>, usize), IrError> {
        list_element_chunks(self.conn(), view_id, element, attr, value, section, limit)
    }

    /// Thin `&self` wrapper over [`fetch_node`].
    pub fn fetch_node(&self, id: NodeId) -> Result<RenderNode, IrError> {
        fetch_node(self.conn(), id)
    }

    /// Thin `&self` wrapper over [`fetch_source_file_id`].
    pub fn fetch_source_file_id(&self, id: NodeId) -> Result<i64, IrError> {
        fetch_source_file_id(self.conn(), id)
    }

    /// Thin `&self` wrapper over [`fetch_range_nodes`].
    pub fn fetch_range_nodes(&self, root_id: NodeId, doc_order_end: i64) -> Result<Vec<RenderNode>, IrError> {
        fetch_range_nodes(self.conn(), root_id, doc_order_end)
    }

    /// Thin `&self` wrapper over [`ancestor_chain`].
    pub fn ancestor_chain(&self, node: NodeId) -> Result<Vec<RenderNode>, IrError> {
        ancestor_chain(self.conn(), node)
    }

    /// Thin `&self` wrapper over [`fetch_attributes_bulk`].
    pub fn fetch_attributes_bulk(
        &self,
        node_ids: &[NodeId],
    ) -> Result<std::collections::HashMap<NodeId, Vec<AttrRow>>, IrError> {
        fetch_attributes_bulk(self.conn(), node_ids)
    }

    /// Thin `&self` wrapper over [`fetch_marker_classes_bulk`].
    pub fn fetch_marker_classes_bulk(
        &self,
        node_ids: &[NodeId],
    ) -> Result<std::collections::HashMap<NodeId, Vec<String>>, IrError> {
        fetch_marker_classes_bulk(self.conn(), node_ids)
    }

    /// Thin `&self` wrapper over
    /// [`list_no_markers_for_element_in_view`].
    pub fn list_no_markers_for_element_in_view(
        &self,
        view_id: ViewId,
        element_name: &str,
    ) -> Result<Vec<String>, IrError> {
        list_no_markers_for_element_in_view(self.conn(), view_id, element_name)
    }
}

// ============================================================================
// Descendant-milestone lookup
// ============================================================================

/// One descendant milestone occurrence discovered inside a chunk.
///
/// Returned by [`list_descendant_milestones_for_chunk`] in document
/// order. Consumers use it to populate an
/// [`crate::processing::label_generator::EvalContext`]'s `descendants`
/// map (`element_name → Vec<AttrView>`) so the label evaluator can
/// resolve `Target::ElementByOccurrence` selectors like "first `<pb>`
/// under this chunk root".
///
/// `attributes` is a plain owned map so the caller can move it into
/// an `AttrView` without an extra allocation. Marker-class projections
/// (`data-behaviour`, `data-pb-level`) are deliberately NOT folded in
/// here: chunk-label evaluation only reads TEI XML attributes, and
/// mixing projected marker data into the same view would leak the
/// CSS-machinery classes into the evaluator's contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MilestoneRef {
    pub node_id: NodeId,
    pub element_name: String,
    pub attributes: std::collections::HashMap<String, String>,
}

/// Add a node's `xml:id` to its attribute map under its TEI name.
///
/// `xml:id` lives on the `nodes` row, never in `attributes`, so a
/// label generator part reading `xml:id` sees it only through this —
/// the same name the DaTEI printers bind it under.
pub(crate) fn insert_xml_id(attrs: &mut std::collections::HashMap<String, String>, xml_id: Option<String>) {
    if let Some(xml_id) = xml_id {
        attrs.insert("xml:id".to_string(), xml_id);
    }
}

/// Descendant milestones for **every** chunk of a view, keyed by chunk
/// root.
///
/// Same per-chunk answer as [`list_descendant_milestones_for_chunk`],
/// gathered in one pass instead of one query per chunk. Every chunk of a
/// file draws from that file's milestone set, so the set is fetched once
/// per file and the rows are then bucketed into chunk ranges in memory.
///
/// The per-file fetch matches `element_name` on its **stored** spelling,
/// which is what lets `idx_nodes_source_element_name` serve the lookup.
/// Case-insensitivity is preserved by resolving each requested name to
/// the spellings actually present, so a request for `pb` still matches a
/// stored `Pb`. Both sides compare with `to_ascii_lowercase`, matching
/// SQLite's `NOCASE`: neither folds non-ASCII, so the two agree.
pub fn list_descendant_milestones_for_view(
    conn: &Connection,
    chunks: &[crate::ir::types::RouteChunk],
    milestone_element_names: &[String],
) -> Result<std::collections::HashMap<NodeId, Vec<MilestoneRef>>, IrError> {
    use std::collections::HashMap;

    let mut out: HashMap<NodeId, Vec<MilestoneRef>> = HashMap::new();
    if milestone_element_names.is_empty() || chunks.is_empty() {
        return Ok(out);
    }

    // Resolve the requested names to the spellings the corpus stores, so
    // the per-file query can compare with `=` and use the index.
    let wanted: std::collections::BTreeSet<String> =
        milestone_element_names.iter().map(|n| n.to_ascii_lowercase()).collect();
    // One `DISTINCT` pass over the whole column, matched in Rust. The
    // corpus holds under a hundred distinct element names, and
    // `idx_nodes_element_name` covers the query, so this is a single
    // index-only walk whose cost does not grow with the number of names
    // requested.
    let stored_names: Vec<String> = {
        let mut stmt = conn.prepare("SELECT DISTINCT element_name FROM nodes WHERE element_name IS NOT NULL")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut found = Vec::new();
        for row in rows {
            let stored = row?;
            if wanted.contains(&stored.to_ascii_lowercase()) {
                found.push(stored);
            }
        }
        found
    };
    if stored_names.is_empty() {
        return Ok(out);
    }

    // Chunk roots carry the file and the range start; group them per
    // file so each file's milestones are fetched once.
    let mut roots_by_file: HashMap<i64, Vec<(NodeId, i64, i64)>> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT source_file_id, doc_order FROM nodes WHERE id = ?1")?;
        for chunk in chunks {
            let (sf, lo): (i64, i64) = stmt.query_row(params![chunk.root_node_id.0], |r| Ok((r.get(0)?, r.get(1)?)))?;
            roots_by_file
                .entry(sf)
                .or_default()
                .push((chunk.root_node_id, lo, chunk.doc_order_end));
        }
    }

    let name_placeholders = std::iter::repeat_n("?", stored_names.len()).collect::<Vec<_>>().join(",");
    let per_file_sql = format!(
        "SELECT id, element_name, doc_order, xml_id FROM nodes \
          WHERE source_file_id = ? \
            AND kind = 'element' \
            AND element_name IN ({name_placeholders}) \
          ORDER BY doc_order ASC"
    );
    let mut per_file = conn.prepare(&per_file_sql)?;

    // (node_id, element_name) for every milestone that lands in a chunk,
    // so attributes can be bulk-fetched once for the whole view.
    let mut placed: Vec<(NodeId, String, Option<String>, NodeId)> = Vec::new();
    for (sf, roots) in &roots_by_file {
        let mut binds: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(1 + stored_names.len());
        binds.push(sf);
        for n in &stored_names {
            binds.push(n);
        }
        let rows: Vec<(i64, String, i64, Option<String>)> = per_file
            .query_map(binds.as_slice(), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        if rows.is_empty() {
            continue;
        }
        // `doc_order > lo AND doc_order <= end`, matching the per-chunk
        // query's exclusive start and inclusive end. `rows` is ordered
        // by `doc_order`, so each chunk's slice is a contiguous run
        // located by binary search: `partition_point` yields the first
        // index past `lo` and the first past `end`.
        let ords: Vec<i64> = rows.iter().map(|(_, _, ord, _)| *ord).collect();
        for (root, lo, end) in roots {
            let from = ords.partition_point(|o| o <= lo);
            let to = ords.partition_point(|o| o <= end);
            for (id, name, _, xml_id) in &rows[from..to] {
                placed.push((NodeId(*id), name.clone(), xml_id.clone(), *root));
            }
        }
    }
    if placed.is_empty() {
        return Ok(out);
    }

    let ids: Vec<NodeId> = {
        let mut v: Vec<NodeId> = placed.iter().map(|(id, _, _, _)| *id).collect();
        v.sort_unstable_by_key(|n| n.0);
        v.dedup();
        v
    };
    let mut attrs_by_node: HashMap<NodeId, Vec<AttrRow>> = HashMap::new();
    for id_chunk in ids.chunks(IN_CLAUSE_CHUNK) {
        let placeholders = std::iter::repeat_n("?", id_chunk.len()).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT node_id, name, value FROM attributes \
              WHERE node_id IN ({placeholders})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let ps: Vec<&dyn rusqlite::ToSql> = id_chunk.iter().map(|n| &n.0 as &dyn rusqlite::ToSql).collect();
        let rows = stmt
            .query_map(ps.as_slice(), |r| {
                Ok(AttrRow {
                    node_id: NodeId(r.get(0)?),
                    name: r.get(1)?,
                    value: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for a in rows {
            attrs_by_node.entry(a.node_id).or_default().push(a);
        }
    }

    for (node_id, element_name, xml_id, root) in placed {
        let mut attributes: HashMap<String, String> = attrs_by_node
            .get(&node_id)
            .map(|rows| rows.iter().map(|a| (a.name.clone(), a.value.clone())).collect())
            .unwrap_or_default();
        insert_xml_id(&mut attributes, xml_id);
        out.entry(root)
            .or_default()
            .push(MilestoneRef { node_id, element_name, attributes });
    }
    Ok(out)
}

/// Enumerate descendant milestones falling within a chunk's
/// `doc_order` range.
///
/// The lookup selects every element-kind node whose lowercased
/// `element_name` is in `milestone_element_names` AND whose
/// `doc_order` lies strictly between the chunk root's `doc_order`
/// and `chunk.doc_order_end` (inclusive of the upper bound, exclusive
/// of the root itself — the chunk root is available separately as
/// the in-scope node and MUST NOT double as one of its own
/// descendants). Confined to the chunk root's `source_file_id`.
///
/// Attributes are bulk-loaded via [`IrDb::fetch_attributes_bulk`] and
/// materialised into per-node `HashMap`s. If a milestone carries no
/// attributes it still appears in the result with an empty map.
///
/// Rows are ordered by `doc_order` ascending — the natural document-
/// order the `Occurrence::First` / `Last` / `Nth` selectors expect.
///
/// # Empty inputs
///
/// - `milestone_element_names.is_empty()` → `Ok(Vec::new())` without touching the DB. Callers
///   should skip the call for `PerFile` splits, where no milestone element name exists.
/// - Chunk covers a preamble-only range with no matching descendants → `Ok(Vec::new())`.
///
/// # Case-insensitive element-name matching
///
/// Matching uses `lower(nodes.element_name) IN (...)` so a milestone
/// picker configured with `"pb"` matches both `<pb>` and `<PB>` in
/// the source. Consumers are expected to lowercase names before
/// building the eval-context descendant map keys.
pub fn list_descendant_milestones_for_chunk(
    conn: &Connection,
    chunk: crate::ir::types::RouteChunk,
    milestone_element_names: &[String],
) -> Result<Vec<MilestoneRef>, IrError> {
    if milestone_element_names.is_empty() {
        return Ok(Vec::new());
    }

    // Look up the chunk root's source_file_id and doc_order in one
    // query so we can bound the descendant scan.
    let (root_sf, root_doc_order): (i64, i64) = conn.query_row(
        "SELECT source_file_id, doc_order FROM nodes WHERE id = ?1",
        params![chunk.root_node_id.0],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;

    // Build the `IN (?, ?, ...)` clause parameters. Names come in from
    // the caller (usually a single element from the SplitRule) so the
    // clause length is tiny — no chunking needed.
    let names_lower: Vec<String> = milestone_element_names.iter().map(|s| s.to_ascii_lowercase()).collect();
    let placeholders = std::iter::repeat_n("?", names_lower.len()).collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT id, element_name, xml_id FROM nodes \
         WHERE source_file_id = ? \
           AND kind = 'element' \
           AND element_name IS NOT NULL \
           AND doc_order > ? \
           AND doc_order <= ? \
           AND lower(element_name) IN ({placeholders}) \
         ORDER BY doc_order ASC"
    );
    let mut stmt = conn.prepare(&sql)?;

    // Bind: source_file, root_doc_order (exclusive), chunk end (inclusive), then names.
    let mut bindings: Vec<Box<dyn rusqlite::ToSql>> = Vec::with_capacity(3 + names_lower.len());
    bindings.push(Box::new(root_sf));
    bindings.push(Box::new(root_doc_order));
    bindings.push(Box::new(chunk.doc_order_end));
    for n in &names_lower {
        bindings.push(Box::new(n.clone()));
    }
    let bind_refs: Vec<&dyn rusqlite::ToSql> = bindings.iter().map(|b| &**b).collect();

    let rows: Vec<(i64, String, Option<String>)> = stmt
        .query_map(bind_refs.as_slice(), |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get(2)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    if rows.is_empty() {
        return Ok(Vec::new());
    }

    // Bulk-fetch attributes for the discovered milestones, chunking
    // the `IN (...)` clause at 900 ids per query (same shape as
    // `IrDb::fetch_attributes_bulk`).
    let node_ids: Vec<NodeId> = rows.iter().map(|(id, _, _)| NodeId(*id)).collect();
    let mut attrs_by_node: std::collections::HashMap<NodeId, Vec<AttrRow>> = std::collections::HashMap::new();
    for chunk_ids in node_ids.chunks(IN_CLAUSE_CHUNK) {
        let placeholders = std::iter::repeat_n("?", chunk_ids.len()).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT node_id, name, value FROM attributes \
             WHERE node_id IN ({placeholders})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let ps: Vec<&dyn rusqlite::ToSql> = chunk_ids.iter().map(|n| &n.0 as &dyn rusqlite::ToSql).collect();
        let attr_rows = stmt
            .query_map(ps.as_slice(), |r| {
                Ok(AttrRow {
                    node_id: NodeId(r.get(0)?),
                    name: r.get(1)?,
                    value: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for a in attr_rows {
            attrs_by_node.entry(a.node_id).or_default().push(a);
        }
    }

    let mut out: Vec<MilestoneRef> = Vec::with_capacity(rows.len());
    for (id, name, xml_id) in rows {
        let node_id = NodeId(id);
        let mut attrs_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        if let Some(attrs) = attrs_by_node.remove(&node_id) {
            for a in attrs {
                attrs_map.insert(a.name, a.value);
            }
        }
        insert_xml_id(&mut attrs_map, xml_id);
        out.push(MilestoneRef { node_id, element_name: name, attributes: attrs_map });
    }

    Ok(out)
}

/// The text of the element `node_id`: its descendant text in document
/// order, with one space wherever a gap inside it is a word boundary
/// ([`Gap::is_boundary`]), none at either end. Read by link values
/// (`dt_printer`) and by the labels of a view without whitespace rules.
///
/// Returns `Ok(String::new())` when the node is missing or has no text
/// descendants.
pub fn element_text_run(conn: &Connection, node_id: NodeId) -> Result<String, IrError> {
    let bounds: Option<(i64, i64, i64)> = conn
        .query_row(
            "SELECT source_file_id, doc_order, subtree_end FROM nodes WHERE id = ?1",
            params![node_id.0],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((sf, doc_order, subtree_end)) = bounds else {
        return Ok(String::new());
    };
    let mut stmt = conn.prepare(
        "SELECT doc_order, subtree_end, kind = 'text', text_value, ws_before, ws_trailing \
         FROM nodes \
         WHERE source_file_id = ?1 \
           AND doc_order > ?2 \
           AND doc_order <= ?3 \
         ORDER BY doc_order ASC",
    )?;
    let mut run = String::new();
    let space = |run: &mut String| {
        if !run.is_empty() && !run.ends_with(' ') {
            run.push(' ');
        }
    };
    let mut open: Vec<(i64, Gap)> = Vec::new();
    let rows = stmt.query_map(params![sf, doc_order, subtree_end], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, bool>(2)?,
            r.get::<_, Option<String>>(3)?,
            crate::ir::types::get_gap(r, 4)?,
            crate::ir::types::get_gap(r, 5)?,
        ))
    })?;
    for row in rows {
        let (order, end, is_text, text, before, trailing) = row?;
        while open.last().is_some_and(|(e, _)| *e < order) {
            if open.pop().is_some_and(|(_, g)| g.is_boundary()) {
                space(&mut run);
            }
        }
        if before.is_boundary() {
            space(&mut run);
        }
        if is_text {
            run.push_str(text.as_deref().unwrap_or(""));
        } else {
            open.push((end, trailing));
        }
    }
    Ok(run.trim_end_matches(' ').to_string())
}

/// The `Open` / `Text` / `Close` events of the subtree of `node_id` in
/// document order, with the load marker classes of its elements.
///
/// `Open.attrs` is every attribute row in stored order, as the renderer
/// builds it, so selectors match the events as they match the rendered DOM.
/// The events are `viewer::render::render_subtree`'s with one more
/// `Space` at each word boundary the page prints nothing for, between two
/// children of element-only content; `tests/whitespace_rules_labels.rs`
/// asserts the two equal over mixed content.
#[allow(clippy::type_complexity)]
pub fn subtree_events(
    conn: &Connection,
    node_id: NodeId,
) -> Result<(Vec<RenderEvent>, HashMap<NodeId, Vec<String>>), IrError> {
    let root = fetch_node(conn, node_id)?;
    let nodes = fetch_range_nodes(conn, node_id, root.subtree_end)?;
    let element_ids: Vec<NodeId> = nodes.iter().filter(|n| n.kind == NodeKind::Element).map(|n| n.id).collect();
    let mut attrs_by_node = fetch_attributes_bulk(conn, &element_ids)?;
    let markers = fetch_marker_classes_bulk(conn, &element_ids)?;

    let mut events = Vec::with_capacity(nodes.len() * 2);
    let mut open: Vec<(i64, String, Option<String>, bool)> = Vec::new();
    let close = |events: &mut Vec<RenderEvent>, (_, name, namespace, trailing)| {
        if trailing {
            events.push(RenderEvent::Space);
        }
        events.push(RenderEvent::Close { name, namespace });
    };
    for (i, n) in nodes.into_iter().enumerate() {
        while open.last().is_some_and(|(end, _, _, _)| *end < n.doc_order) {
            close(&mut events, open.pop().unwrap());
        }
        // The root's own gap lies outside the subtree.
        if i > 0 && n.ws_before.is_boundary() {
            events.push(RenderEvent::Space);
        }
        match n.kind {
            NodeKind::Element => {
                let name = n.element_name.unwrap_or_else(|| "_unknown".to_string());
                let attrs = attrs_by_node
                    .remove(&n.id)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|a| (a.name, a.value))
                    .collect();
                events.push(RenderEvent::Open {
                    node_id: n.id,
                    name: name.clone(),
                    namespace: n.namespace.clone(),
                    xml_id: n.xml_id,
                    durable_id: n.durable_id,
                    attrs,
                });
                open.push((n.subtree_end, name, n.namespace, n.ws_trailing.is_boundary()));
            }
            NodeKind::Text => {
                if let Some(text) = n.text_value {
                    events.push(RenderEvent::Text { node_id: n.id, text });
                }
            }
        }
    }
    while let Some(element) = open.pop() {
        close(&mut events, element);
    }
    Ok((events, markers))
}

// ----------------------------------------------------------------
// ref_edges directional queries (page-setup slot model)
// ----------------------------------------------------------------

/// Look up a chunk's `(root_node_id, doc_order_end, source_file_id,
/// root_doc_order)` from `route_map` + `nodes` in one round-trip.
///
/// Keyed on `root_node_id` — the chunk's stable identity, which
/// survives reorder and rebuild. The render path resolves the caller's
/// chunk position against `chunk_orders.order_index` once
/// ([`crate::ir::route::list_route_map_ordered`]) and passes the
/// resolved root down, so body, milestone stamping and slot resolution
/// all key off the same chunk.
///
/// Returns `Ok(None)` when no `route_map` row for `(view_id,
/// root_node_id)` exists. Callers surface that as "no matches" rather
/// than an error.
pub fn lookup_chunk_bounds(
    conn: &impl crate::Reads,
    view_id: ViewId,
    root_node_id: NodeId,
) -> Result<Option<(i64, i64, i64, i64)>, IrError> {
    let conn = crate::handle::conn(conn);
    conn.query_row(
        "SELECT rm.root_node_id, rm.doc_order_end, n.source_file_id, n.doc_order \
         FROM route_map rm \
         JOIN nodes n ON n.id = rm.root_node_id \
         WHERE rm.view_id = ?1 AND rm.root_node_id = ?2",
        params![view_id.0, root_node_id.0],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        },
    )
    .optional()
    .map_err(IrError::from)
}

/// Which end of a `ref_edges` row a chunk is scoped by.
#[derive(Clone, Copy)]
enum EdgeEnd {
    Source,
    Target,
}

/// Resolved `ref_edges` whose `end` node counts for the chunk
/// `(view_id, root_node_id)`.
///
/// A node counts for the chunk when a leaf of it lies in the chunk's
/// inclusive range (see [`crate::ir::presence`]). In a split view the
/// nodes that start before the range and still count are exactly the chunk
/// root's ancestors; the query adds them so the range stays an index
/// range. In any other view the chunk root's ancestors do not count and
/// the node's start tag must lie in the range.
fn list_ref_edges_for_chunk(
    conn: &Connection,
    view_id: ViewId,
    root_node_id: NodeId,
    end: EdgeEnd,
) -> Result<Vec<(NodeId, NodeId)>, IrError> {
    let Some((root_id, doc_order_end, source_file_id, root_doc_order)) =
        lookup_chunk_bounds(conn, view_id, root_node_id)?
    else {
        return Ok(Vec::new());
    };
    let ancestors_of: Option<i64> = matches!(
        crate::ir::view_config::resolve_chunking(conn, view_id)?,
        crate::ir::view_config::Chunking::Split
    )
    .then_some(root_id);

    let (join_column, order_by) = match end {
        EdgeEnd::Source => ("source_node_id", "e.source_node_id ASC, e.position ASC"),
        EdgeEnd::Target => ("target_node_id", "e.target_node_id ASC, e.source_node_id ASC, e.position ASC"),
    };
    let mut stmt = conn.prepare(&format!(
        "WITH RECURSIVE anc(id) AS ( \
             SELECT parent_id FROM nodes WHERE id = ?4 AND parent_id IS NOT NULL \
             UNION ALL \
             SELECT n.parent_id FROM nodes n JOIN anc ON n.id = anc.id \
              WHERE n.parent_id IS NOT NULL) \
         SELECT e.source_node_id, e.target_node_id \
         FROM ref_edges e \
         JOIN nodes x ON x.id = e.{join_column} \
         WHERE e.target_unresolved = 0 \
           AND e.target_node_id IS NOT NULL \
           AND x.source_file_id = ?1 \
           AND (x.doc_order BETWEEN ?2 AND ?3 OR x.id IN anc) \
           AND {present} \
         ORDER BY {order_by}",
        present = crate::ir::presence::present_in_range_sql("x", "?2", "?3"),
    ))?;
    let rows = stmt
        .query_map(params![source_file_id, root_doc_order, doc_order_end, ancestors_of], |r| {
            Ok((NodeId(r.get::<_, i64>(0)?), NodeId(r.get::<_, i64>(1)?)))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// List resolved `ref_edges` whose source node counts for the chunk
/// identified by `(view_id, root_node_id)`.
///
/// A node counts for the chunk when a leaf of it (a node with
/// `subtree_end = doc_order`) lies in the chunk's inclusive range
/// `[root.doc_order .. doc_order_end]` of the same `source_file_id`; see
/// [`crate::ir::presence`]. In a split view the nodes that start before
/// the range and still count are exactly the chunk root's ancestors, which
/// the query adds so the range stays an index range. In any other view the
/// node's start tag must lie in the range. Both bounds come from
/// `route_map` + the chunk root's `nodes` row.
///
/// Filters to `target_unresolved = 0` — unresolved edges never
/// participate in slot-render filtering. Returned pairs are
/// `(source_node_id, target_node_id)`; the target `NodeId` is
/// guaranteed non-null because `target_unresolved = 0` implies the
/// resolver wrote a concrete `target_node_id`.
///
/// Ordering is `(source_node_id ASC, position ASC)` so a source with
/// a multi-token attribute keeps its intra-attribute order. Callers
/// that don't care may treat this as an unordered set.
///
/// Empty-result cases:
/// - unknown `(view_id, root_node_id)` → `Ok(Vec::new())`
/// - chunk has no outgoing resolved edges → `Ok(Vec::new())`
pub fn list_ref_edges_outgoing_from_chunk(
    conn: &Connection,
    view_id: ViewId,
    root_node_id: NodeId,
) -> Result<Vec<(NodeId, NodeId)>, IrError> {
    list_ref_edges_for_chunk(conn, view_id, root_node_id, EdgeEnd::Source)
}

/// List resolved `ref_edges` whose target node counts for the chunk
/// identified by `(view_id, root_node_id)`. Direction inverse of
/// [`list_ref_edges_outgoing_from_chunk`].
///
/// The counting rule is the same as the outgoing helper's, applied to the
/// TARGET node instead of the source. This is the "who points at me"
/// query the slot model's `keep_only_sources_linking_to_chunk` flag needs.
///
/// Filters to `target_unresolved = 0`. Returned pairs are
/// `(source_node_id, target_node_id)` — same shape as the outgoing
/// helper for symmetry, even though the target is what was scoped.
///
/// Ordering: `(target_node_id ASC, source_node_id ASC, position ASC)`
/// so all edges into a given target group together. Empty-result
/// cases mirror the outgoing helper.
pub fn list_ref_edges_incoming_to_chunk(
    conn: &Connection,
    view_id: ViewId,
    root_node_id: NodeId,
) -> Result<Vec<(NodeId, NodeId)>, IrError> {
    list_ref_edges_for_chunk(conn, view_id, root_node_id, EdgeEnd::Target)
}

/// The statement of [`nodes_in_doc_range`] for `ids` candidates. The unary
/// plus keeps the planner on the `id` lookup: the range would otherwise be
/// scanned over the whole subtree instead of the candidates.
pub fn nodes_in_doc_range_sql(ids: usize) -> String {
    format!(
        "SELECT id FROM nodes \
         WHERE id IN ({}) AND +source_file_id = ? AND +doc_order BETWEEN ? AND ?",
        name_placeholders(ids)
    )
}

/// The nodes of `nodes` that lie in `[lo, hi]` of one source file.
///
/// Chunks the `IN (...)` clause at [`IN_CLAUSE_CHUNK`] ids per query.
pub fn nodes_in_doc_range(
    conn: &impl crate::Reads,
    nodes: &[NodeId],
    source_file_id: i64,
    lo: i64,
    hi: i64,
) -> Result<HashSet<NodeId>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out = HashSet::new();
    for batch in nodes.chunks(IN_CLAUSE_CHUNK) {
        let sql = nodes_in_doc_range_sql(batch.len());
        let mut stmt = conn.prepare(&sql)?;
        let binds = batch.iter().map(|n| n.0).chain([source_file_id, lo, hi]);
        let rows = stmt.query_map(rusqlite::params_from_iter(binds), |r| r.get::<_, i64>(0).map(NodeId))?;
        for row in rows {
            out.insert(row?);
        }
    }
    Ok(out)
}

/// The statement of [`list_highlight_matches`] for `ids` candidates. The id
/// list leads, so the three leading parameters keep a fixed position
/// whatever the batch size.
pub fn highlight_matches_sql(ids: usize) -> String {
    format!(
        "SELECT n.id FROM nodes n \
         WHERE n.kind = 'element' \
           AND (?1 IS NULL OR LOWER(n.element_name) = ?1) \
           AND ( \
               ?2 IS NULL OR EXISTS ( \
                   SELECT 1 FROM attributes a \
                   WHERE a.node_id = n.id \
                     AND LOWER(a.name) = ?2 \
                     AND a.value = ?3 \
               ) \
           ) \
           AND n.id IN ({}) \
         ORDER BY n.doc_order ASC",
        (4..4 + ids).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",")
    )
}

/// Of the candidate `nodes`, those matching the selection below.
///
/// `nodes` are the candidates; nothing outside them is returned.
///
/// Two selection shapes, driven by which arguments are `Some`:
///
/// - `elem` — TEI local name, matched case-insensitively. `xml_name` preserves the authored casing
///   (`persName`), and the emitter lowercases irreversibly, so the TEI name is the addressable
///   form. The parameter is lowered here rather than wrapped in a second `LOWER()`, matching
///   [`crate::viewer::slot_render`].
/// - `attr` + `attr_value` — attribute name (case-insensitive, as in the picker filters) and value
///   (case-**sensitive**: values are data). Only meaningful as a pair.
///
/// When both shapes are given they are ANDed: an element of that name
/// carrying that attribute pair.
///
/// The join cannot fan out because `attributes` has
/// `PRIMARY KEY (node_id, name)` — at most one row per `(node, name)`,
/// so a matched node appears exactly once.
///
/// `xml:id` is **not** reachable here: load diverts it to
/// `nodes.xml_id` and never writes it to `attributes`, so no `attr`
/// value can select it.
///
/// Chunks the `IN (...)` clause at [`IN_CLAUSE_CHUNK`] ids per query;
/// the result is in `doc_order` within each chunk.
pub fn list_highlight_matches(
    conn: &impl crate::Reads,
    nodes: &[NodeId],
    elem: Option<&str>,
    attr: Option<&str>,
    attr_value: Option<&str>,
) -> Result<Vec<NodeId>, IrError> {
    let conn = crate::handle::conn(conn);
    let elem_lowered = elem.map(str::to_lowercase);
    let attr_lowered = attr.map(str::to_lowercase);
    let pair = attr_lowered.as_deref().zip(attr_value);

    let mut out = Vec::new();
    for batch in nodes.chunks(IN_CLAUSE_CHUNK) {
        // One statement covering both shapes: each arm is a no-op when
        // its parameter is NULL (`? IS NULL OR …`). The id list leads, so
        // the six trailing parameters keep a fixed position whatever the
        // batch size.
        let sql = highlight_matches_sql(batch.len());
        let mut stmt = conn.prepare(&sql)?;
        let head: [Box<dyn rusqlite::ToSql>; 3] = [
            Box::new(elem_lowered.clone()),
            Box::new(pair.map(|(name, _)| name.to_string())),
            Box::new(pair.map(|(_, value)| value.to_string())),
        ];
        let binds = head
            .iter()
            .map(|b| b.as_ref())
            .chain(batch.iter().map(|n| &n.0 as &dyn rusqlite::ToSql));
        let rows = stmt.query_map(rusqlite::params_from_iter(binds), |r| r.get::<_, i64>(0).map(NodeId))?;
        for row in rows {
            out.push(row?);
        }
    }
    Ok(out)
}

/// One chunk that contains occurrences of a jump target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementChunkHit {
    /// The chunk's **display position** — `chunk_orders.order_index`,
    /// which is what a `?chunk=` URL means. Not `route_map.chunk_idx`:
    /// reordering chunks changes the position without changing the
    /// load-time index.
    pub chunk: usize,
    /// The persisted chunk label, or a 1-based fallback when none is set.
    pub label: String,
    /// Occurrences within this chunk, after the section filter.
    pub hits: usize,
}

/// Which document section occurrences must fall in.
///
/// Mirrors the Elements tab's own filter, whose default is `<text>` only.
/// Results that ignored it would contradict the rows the operator is
/// looking at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionFilter {
    pub text: bool,
    pub header: bool,
}

impl Default for SectionFilter {
    /// `<text>` only — the Elements tab's own default.
    fn default() -> Self {
        Self { text: true, header: false }
    }
}

/// The `SELECT` body shared by the page query and the total count, so the
/// two cannot drift into disagreeing about what matches. `name_ph` is the
/// `?, ?, …` placeholder list for the element-name spellings; the caller
/// binds, in order: `view_id`, the spellings, `attr`, `value`,
/// `section.text`, `section.header`.
///
/// Element names are matched with `element_name IN (…)` against their
/// stored spellings (resolved by the caller), so the query never
/// lower-cases the indexed column — `idx_nodes_source_element_name`
/// serves the join. Casing is normalised at the boundary, not in SQL.
fn element_chunks_from(name_ph: &str) -> String {
    format!(
        "\
     FROM route_map rm \
     JOIN nodes root ON root.id = rm.root_node_id \
     JOIN chunk_orders co \
          ON co.view_id = rm.view_id AND co.root_node_id = rm.root_node_id \
     LEFT JOIN chunk_labels cl \
          ON cl.view_id = rm.view_id AND cl.root_node_id = rm.root_node_id \
     JOIN nodes n \
          ON n.source_file_id = root.source_file_id \
         AND n.kind = 'element' \
         AND n.doc_order BETWEEN root.doc_order AND rm.doc_order_end \
         AND n.element_name IN ({name_ph}) \
     WHERE rm.view_id = ? \
       AND (? IS NULL OR EXISTS ( \
             SELECT 1 FROM attributes a \
             WHERE a.node_id = n.id \
               AND LOWER(a.name) = ? \
               AND (? IS NULL OR a.value = ?) \
           )) \
       AND ( \
         (? = 1 AND EXISTS ( \
            SELECT 1 FROM section_roots s \
             WHERE s.section = 'text' \
               AND s.source_file_id = n.source_file_id \
               AND s.lo <= n.doc_order AND s.hi >= n.doc_order)) \
         OR \
         (? = 1 AND EXISTS ( \
            SELECT 1 FROM section_roots s \
             WHERE s.section = 'teiHeader' \
               AND s.source_file_id = n.source_file_id \
               AND s.lo <= n.doc_order AND s.hi >= n.doc_order)) \
       ) \
     GROUP BY co.order_index, cl.label"
    )
}

/// Ensure the `<text>` / `<teiHeader>` interval set exists as an
/// indexed TEMP table named `section_roots` on `conn`.
///
/// [`ELEMENT_CHUNKS_FROM`] tests section membership per candidate node.
/// Against `nodes` directly that subquery is correlated, so SQLite
/// re-runs it for every candidate — millions of times for a common
/// element. Wrapping the interval set in a CTE does not break the
/// correlation (SQLite flattens it back); materialising into an indexed
/// TEMP table does, turning each probe into a seek over a few thousand
/// rows.
///
/// Idempotent, and deliberately so: building the table scans `nodes`
/// for every section root in the database — a cost that must be paid
/// once per connection, not once per call. Connections are per-request,
/// so the table dies with the request and needs no explicit teardown.
fn ensure_section_roots(conn: &Connection) -> Result<(), IrError> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM temp.sqlite_master \
          WHERE type = 'table' AND name = 'section_roots')",
        [],
        |r| r.get::<_, i64>(0).map(|n| n != 0),
    )?;
    if exists {
        return Ok(());
    }
    conn.execute_batch(
        "CREATE TEMP TABLE section_roots AS \
             SELECT source_file_id, element_name AS section, \
                    doc_order AS lo, subtree_end AS hi \
               FROM nodes \
              WHERE element_name IN ('text', 'teiHeader'); \
         CREATE INDEX temp.idx_section_roots \
             ON section_roots(source_file_id, section, lo, hi);",
    )?;
    Ok(())
}

/// Chunks containing occurrences of `element`, busiest first, plus the
/// total number of matching chunks.
///
/// Powers the Elements tab's "jump to chunk" control. Deliberately a
/// *node* query, not a value-variant match: jump and highlight are
/// decoupled, so this only has to find where an element occurs.
/// Combinators, pseudo-elements and marker classes are dropped upstream by
/// `selector_jump_target`, which is why the bounded selector subset used
/// for value-variants does not constrain jumping.
///
/// `attr`/`value` narrow by one attribute predicate: both together is an
/// equality test, `attr` alone tests presence. This matters — a variant
/// styling `[data-rend="bold"]` in a corpus with no `bold` must report
/// **0**, where an element-level count would say 42.
///
/// The `attributes` lookup cannot fan out: `PRIMARY KEY (node_id, name)`
/// means at most one row per `(node, name)`, so each node counts once.
///
/// The returned total is **not** bounded by `limit`, so the caller can
/// render "showing 10 of 34" rather than letting a silent cap read as the
/// whole answer.
pub fn list_element_chunks(
    conn: &Connection,
    view_id: ViewId,
    element: &str,
    attr: Option<&str>,
    value: Option<&str>,
    section: SectionFilter,
    limit: usize,
) -> Result<(Vec<ElementChunkHit>, usize), IrError> {
    // Neither section selected can only mean "show nothing"; short-circuit
    // rather than running SQL that cannot match.
    if !section.text && !section.header {
        return Ok((Vec::new(), 0));
    }
    // Resolve the element to its stored spellings so the join matches with
    // `=` on the indexed column; no stored spelling means no occurrence.
    let spellings = element_name_spellings(conn, &[element])?;
    if spellings.is_empty() {
        return Ok((Vec::new(), 0));
    }
    // Attribute names are stored as authored (no load-time folding) and
    // carry no spelling table, so the predicate keeps `LOWER(a.name)`; it
    // is a PK point-lookup per candidate node, not an index scan.
    let attr_lc = attr.map(str::to_lowercase);

    ensure_section_roots(conn)?;

    // A `file_based` view with no chunking has one unit, holding every
    // occurrence in its bound files: one row, at position 0, named after
    // the view.
    if super::view_config::resolve_unit_model(conn, view_id)? == super::view_config::UnitModel::Whole {
        let sql = format!(
            "SELECT COUNT(*) FROM view_files vf \
             JOIN nodes n \
                  ON n.source_file_id = vf.source_file_id \
                 AND n.kind = 'element' \
                 AND n.element_name IN ({}) \
             WHERE vf.view_id = ? AND vf.kind = 'tei' \
               AND (? IS NULL OR EXISTS ( \
                     SELECT 1 FROM attributes a \
                     WHERE a.node_id = n.id \
                       AND LOWER(a.name) = ? \
                       AND (? IS NULL OR a.value = ?))) \
               AND ( \
                 (? = 1 AND EXISTS ( \
                    SELECT 1 FROM section_roots s \
                     WHERE s.section = 'text' \
                       AND s.source_file_id = n.source_file_id \
                       AND s.lo <= n.doc_order AND s.hi >= n.doc_order)) \
                 OR \
                 (? = 1 AND EXISTS ( \
                    SELECT 1 FROM section_roots s \
                     WHERE s.section = 'teiHeader' \
                       AND s.source_file_id = n.source_file_id \
                       AND s.lo <= n.doc_order AND s.hi >= n.doc_order)) \
               )",
            name_placeholders(spellings.len())
        );
        let mut held: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        for sp in &spellings {
            held.push(Box::new(sp.clone()));
        }
        held.push(Box::new(view_id.0));
        held.push(Box::new(attr_lc.clone()));
        held.push(Box::new(attr_lc.clone()));
        held.push(Box::new(value.map(str::to_string)));
        held.push(Box::new(value.map(str::to_string)));
        held.push(Box::new(section.text as i64));
        held.push(Box::new(section.header as i64));
        let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
        let hits: i64 = conn.query_row(&sql, refs.as_slice(), |r| r.get(0))?;
        if hits == 0 {
            return Ok((Vec::new(), 0));
        }
        let label: String =
            conn.query_row("SELECT label FROM views WHERE id = ?1", params![view_id.0], |r| r.get(0))?;
        return Ok((vec![ElementChunkHit { chunk: 0, label, hits: hits as usize }], 1));
    }

    // Shared bind order for both the page and count queries, matching the
    // placeholder order in `element_chunks_from`: the `IN (…)` spellings
    // (in the JOIN) come first, then `view_id`, then the attr/value and
    // section flags.
    let from = element_chunks_from(&name_placeholders(spellings.len()));
    let base_binds = |extra: Option<i64>| -> Vec<Box<dyn rusqlite::ToSql>> {
        let mut v: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        for s in &spellings {
            v.push(Box::new(s.clone()));
        }
        v.push(Box::new(view_id.0));
        // Attr block placeholders, in SQL order:
        //   `? IS NULL` (attr), `LOWER(a.name) = ?` (attr),
        //   `? IS NULL` (value), `a.value = ?` (value).
        v.push(Box::new(attr_lc.clone()));
        v.push(Box::new(attr_lc.clone()));
        v.push(Box::new(value.map(str::to_string)));
        v.push(Box::new(value.map(str::to_string)));
        v.push(Box::new(section.text as i64));
        v.push(Box::new(section.header as i64));
        if let Some(x) = extra {
            v.push(Box::new(x));
        }
        v
    };

    // Positional hits per chunk (the node's natural chunk). No `LIMIT`
    // here: relocation chunks (below) merge in before ranking, so the
    // page can only be truncated after both sources are combined.
    let positional_sql = format!(
        "SELECT co.order_index, cl.label, COUNT(n.id) AS hits {from} \
         ORDER BY co.order_index ASC"
    );
    // `hits` per (order_index) — a relocation chunk merges by summing.
    let mut hits_by_chunk: std::collections::HashMap<i64, usize> = std::collections::HashMap::new();
    let mut label_by_chunk: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
    {
        let held = base_binds(None);
        let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
        let mut stmt = conn.prepare(&positional_sql)?;
        let mut rows = stmt.query(refs.as_slice())?;
        while let Some(r) = rows.next()? {
            let chunk: i64 = r.get(0)?;
            let label: Option<String> = r.get(1)?;
            let hits: i64 = r.get(2)?;
            *hits_by_chunk.entry(chunk).or_insert(0) += hits as usize;
            if let Some(l) = label {
                label_by_chunk.entry(chunk).or_insert(l);
            }
        }
    }

    // Relocation hits: the element's matching nodes that a slot renders
    // in a chunk beyond their positional one. A relocated node can also
    // appear positionally (via the main slot), so this AUGMENTS the map
    // — same-chunk overlap sums, new chunks are added. The element/attr
    // predicate mirrors the positional query so the two agree on what a
    // "match" is (`slot_relocation_membership` is per-node, so no chunk
    // range needed — the chunk is stored).
    let reloc_names = name_placeholders(spellings.len());
    let reloc_sql = format!(
        "SELECT srm.chunk_index, COUNT(*) AS hits \
         FROM slot_relocation_membership srm \
         JOIN nodes n ON n.id = srm.node_id \
         WHERE srm.view_id = ? \
           AND n.kind = 'element' \
           AND n.element_name IN ({reloc_names}) \
           AND (? IS NULL OR EXISTS ( \
                 SELECT 1 FROM attributes a \
                 WHERE a.node_id = n.id \
                   AND LOWER(a.name) = ? \
                   AND (? IS NULL OR a.value = ?))) \
           AND ( \
             (? = 1 AND EXISTS ( \
                SELECT 1 FROM section_roots s \
                 WHERE s.section = 'text' \
                   AND s.source_file_id = n.source_file_id \
                   AND s.lo <= n.doc_order AND s.hi >= n.doc_order)) \
             OR \
             (? = 1 AND EXISTS ( \
                SELECT 1 FROM section_roots s \
                 WHERE s.section = 'teiHeader' \
                   AND s.source_file_id = n.source_file_id \
                   AND s.lo <= n.doc_order AND s.hi >= n.doc_order)) \
           ) \
         GROUP BY srm.chunk_index"
    );
    {
        let mut held: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(view_id.0)];
        for s in &spellings {
            held.push(Box::new(s.clone()));
        }
        held.push(Box::new(attr_lc.clone()));
        held.push(Box::new(attr_lc.clone()));
        held.push(Box::new(value.map(str::to_string)));
        held.push(Box::new(value.map(str::to_string)));
        held.push(Box::new(section.text as i64));
        held.push(Box::new(section.header as i64));
        let refs: Vec<&dyn rusqlite::ToSql> = held.iter().map(|b| &**b).collect();
        let mut stmt = conn.prepare(&reloc_sql)?;
        let mut rows = stmt.query(refs.as_slice())?;
        while let Some(r) = rows.next()? {
            let chunk: i64 = r.get(0)?;
            let hits: i64 = r.get(1)?;
            *hits_by_chunk.entry(chunk).or_insert(0) += hits as usize;
        }
    }

    // Labels for any relocation-only chunk not seen positionally: fetch
    // `order_index → label` for the whole view and fill the gaps.
    let missing_labels: Vec<i64> = hits_by_chunk
        .keys()
        .copied()
        .filter(|c| !label_by_chunk.contains_key(c))
        .collect();
    if !missing_labels.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT co.order_index, cl.label \
             FROM chunk_orders co \
             JOIN chunk_labels cl \
               ON cl.view_id = co.view_id AND cl.root_node_id = co.root_node_id \
             WHERE co.view_id = ?1",
        )?;
        let labels = stmt
            .query_map(params![view_id.0], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<std::collections::HashMap<i64, String>, _>>()?;
        for c in missing_labels {
            if let Some(l) = labels.get(&c) {
                label_by_chunk.insert(c, l.clone());
            }
        }
    }

    let total = hits_by_chunk.len();
    let mut hits: Vec<ElementChunkHit> = hits_by_chunk
        .into_iter()
        .map(|(chunk, hits)| ElementChunkHit {
            chunk: chunk as usize,
            label: label_by_chunk
                .get(&chunk)
                .cloned()
                .unwrap_or_else(|| format!("Chunk {}", chunk + 1)),
            hits,
        })
        .collect();
    // Busiest first, ties by reading order — matching the prior ORDER BY.
    hits.sort_by(|a, b| b.hits.cmp(&a.hits).then(a.chunk.cmp(&b.chunk)));
    hits.truncate(limit);
    Ok((hits, total))
}

/// Lowercased element names occurring in the view's bound TEI.
///
/// Scoped on `route_map` — what actually renders — rather than `view_files`,
/// which can hold TEI whose route map was never built. Whole-file rather than
/// per-chunk interval: chunk tiling is exhaustive so the two agree, and where
/// they could differ the whole-file form is coarser and therefore safer for a
/// caller that DELETES rows on a negative answer.
pub fn occurring_element_names(
    conn: &Connection,
    view_id: ViewId,
) -> Result<std::collections::HashSet<String>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT LOWER(n.element_name) \
         FROM nodes n \
         WHERE n.kind = 'element' \
           AND n.element_name IS NOT NULL \
           AND n.source_file_id IN ( \
               SELECT DISTINCT rn.source_file_id \
               FROM route_map rm \
               JOIN nodes rn ON rn.id = rm.root_node_id \
               WHERE rm.view_id = ?1 \
           )",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| r.get::<_, String>(0))?
        .collect::<Result<std::collections::HashSet<_>, _>>()?;
    Ok(rows)
}

/// Distinct `(element, attr, value)` triples occurring in the view's bound TEI,
/// with element and attribute name lowercased and the value byte-exact.
///
/// Only real XML attributes: this reads `attributes`, so anything the pipeline
/// synthesises (projected marker classes, render-time milestone attributes,
/// values diverted to `nodes` columns) is deliberately absent. A caller that
/// deletes on a negative answer must therefore never consult this for such a
/// selector — see the never-filter guard in `edited_css_seed`.
///
/// The attribute name is lowercased because the ODD path preserves source
/// casing in the selector (`@sameAs` → `data-sameAs`) while the emitter
/// lowercases, so the two only meet in lower case.
pub fn occurring_attr_triples(
    conn: &Connection,
    view_id: ViewId,
) -> Result<std::collections::HashSet<(String, String, String)>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT LOWER(n.element_name), LOWER(a.name), a.value \
         FROM nodes n \
         JOIN attributes a ON a.node_id = n.id \
         WHERE n.kind = 'element' \
           AND n.element_name IS NOT NULL \
           AND n.source_file_id IN ( \
               SELECT DISTINCT rn.source_file_id \
               FROM route_map rm \
               JOIN nodes rn ON rn.id = rm.root_node_id \
               WHERE rm.view_id = ?1 \
           )",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })?
        .collect::<Result<std::collections::HashSet<_>, _>>()?;
    Ok(rows)
}
