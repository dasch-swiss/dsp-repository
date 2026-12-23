//! Reading one window of a driven grid out of the IR.
//!
//! The renderer asks for a window by position and gets back the rows
//! and cells to paint, already placed on the view's column axis. All
//! the alignment decisions were made when the driving file was
//! written; this only reads them back.

use std::collections::HashMap;

use rusqlite::{params, Connection};

use super::view_config::{resolve_column_axis, ColumnAxis};
use super::{IrError, NodeId, SourceFileId, ViewId};

/// One column of the axis a window is painted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrivenColumn {
    /// The declared `@domains` entry, without its `#`.
    pub col_id: String,
    /// Where this column's cell sits in the window's own `@domains`
    /// order, or `None` when the window does not declare it — a
    /// `union` axis renders that blank.
    pub source_col_idx: Option<i64>,
}

/// One cell of a driven row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrivenCell {
    pub col_id: String,
    /// The cell's position on the painted axis.
    pub col_idx: i64,
    /// The node this cell paints. `None` for a declared absence, for
    /// a pointer that did not resolve, and for a column the window
    /// does not declare — all three paint an empty cell, which is why
    /// the renderer does not distinguish them.
    pub node_id: Option<NodeId>,
}

/// One declared alignment of a window, across the full axis.
///
/// A `<link>`: the assertion that these nodes correspond. It says
/// nothing about presentation — how many bands it paints, and what
/// they look like, is the band definition's business.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alignment {
    /// The declared `<link xml:id>` — the routing id.
    pub alignment_id: String,
    /// Its position within the window, in declaration order.
    pub alignment_idx: i64,
    /// What the driving file declared this alignment to be
    /// (`@type`), or `None` when it declared nothing. A band guard
    /// selects on it.
    pub alignment_type: Option<String>,
    /// Which element declared it: `"link"` or `"ptr"`. Always present,
    /// so a guard on it answers even for a file that declares no types.
    pub alignment_kind: String,
    pub cells: Vec<DrivenCell>,
}

/// One window, ready to paint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrivenWindow {
    /// The declared `<linkGrp xml:id>`.
    pub window_id: String,
    /// The axis this window's rows are painted on.
    pub columns: Vec<DrivenColumn>,
    pub alignments: Vec<Alignment>,
}

/// The view's column axis, resolved once.
///
/// Under [`ColumnAxis::Union`] this is the ordered union across every
/// window: each window's `@domains` in declaration order, with a
/// column appended the first time any window names it. Window order
/// is `window_idx`, so the axis is a pure function of the artefact —
/// two loads of the same file give the same axis.
///
/// It reads the stored axis whatever the column-axis setting;
/// [`read_window`] decides which columns a window paints.
///
/// # Read, not derived
///
/// This reads `driven_axis`, which
/// [`driving_file::load`](super::driving_file::load) materialises. It
/// used to derive the axis on every call, by joining `driven_column` to
/// `driven_window` across every window and keeping each column's first
/// sighting — 5,580 rows to answer a six-value question on the Bibles
/// corpus, measured at 2.86 ms, and `read_window` calls it once per
/// window painted. That was 32% of the time to paint one window.
///
/// The axis is the same for every window of a view and only a load can
/// change it (`driven_column` has exactly one writer), so it is computed
/// once there. `tests/axis_equiv.rs` pins the stored form against the
/// derived one, including a corpus where two windows declare their
/// columns in different orders.
pub fn union_axis(conn: &impl crate::Reads, view_id: ViewId) -> Result<Vec<String>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare_cached("SELECT col_id FROM driven_axis WHERE view_id = ?1 ORDER BY axis_index")?;
    let rows = stmt.query_map(params![view_id.0], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// One element a heading generator may target, with the attributes it
/// carries and the values they take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclarationElement {
    pub name: String,
    pub attributes: Vec<(String, Vec<String>)>,
}

/// The elements a view's `<witness>` declarations hold, as the choices
/// a heading generator targets.
///
/// The declarations are the vocabulary here, not the view's loaded
/// elements: a driving file's declarations are not stored in `nodes`, so
/// nothing it declares reaches that table. Names are lowercased local names, as the
/// generator matches them, and the union across every column — a
/// witness carrying an element its neighbours lack still offers it.
#[allow(clippy::type_complexity)]
pub fn declaration_elements(conn: &Connection, view_id: ViewId) -> Result<Vec<DeclarationElement>, IrError> {
    let mut stmt = conn.prepare("SELECT decl_json FROM driven_column_meta WHERE view_id = ?1 ORDER BY col_id")?;
    let decls = stmt
        .query_map(params![view_id.0], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;

    // Name -> attribute -> values, all insertion-ordered so the picker
    // meets them in the order the declarations do.
    let mut elements: Vec<(String, Vec<(String, Vec<String>)>)> = Vec::new();
    for decl in &decls {
        let Some(ctx) = crate::ir::declaration_context::read_declaration(decl) else {
            continue;
        };
        for (name, views) in &ctx.descendants {
            let slot = match elements.iter().position(|(n, _)| n == name) {
                Some(i) => &mut elements[i].1,
                None => {
                    elements.push((name.clone(), Vec::new()));
                    &mut elements.last_mut().expect("just pushed").1
                }
            };
            for view in views {
                for (attr, value) in view {
                    let values = match slot.iter().position(|(a, _)| a == attr) {
                        Some(i) => &mut slot[i].1,
                        None => {
                            slot.push((attr.clone(), Vec::new()));
                            &mut slot.last_mut().expect("just pushed").1
                        }
                    };
                    if !values.contains(value) {
                        values.push(value.clone());
                    }
                }
            }
        }
    }
    Ok(elements
        .into_iter()
        .map(|(name, attributes)| DeclarationElement { name, attributes })
        .collect())
}

/// The heading generator a view's columns are labelled by: the one it
/// stores, or the default.
///
/// The default targets the declaration's own `<abbr>` — today's
/// behaviour, expressed as configuration rather than as code. An
/// operator who wants `<abbr type="siglum">` narrows the occurrence; one
/// who wants the `<title>` changes the name.
///
/// `FirstAtDepth { depth: 1 }`, not `First`: a declaration whose
/// `<bibl>` also holds an `<abbr>` has two, and the positional
/// selectors take whichever comes first in document order. Depth is
/// what picks the declaration's own.
pub fn heading_generator(conn: &impl crate::Reads, view_id: ViewId) -> Result<crate::config::LabelGenerator, IrError> {
    let conn = crate::handle::conn(conn);
    let stored = crate::ir::view_config::get::<crate::config::LabelGenerator>(
        conn,
        view_id,
        &crate::ir::view_config::ViewConfigKey::ViewColumnHeadingGenerator,
    )?;
    Ok(stored.unwrap_or_else(default_heading_generator))
}

/// The heading an unconfigured view shows: the declaration's own
/// `<abbr>`.
fn default_heading_generator() -> crate::config::LabelGenerator {
    use crate::config::{LabelGenerator, LabelPart, Occurrence, Target};
    LabelGenerator {
        inject_at: Default::default(),
        parts: vec![LabelPart::ElementText {
            target: Target::ElementByOccurrence {
                name: "abbr".to_string(),
                occurrence: Occurrence::FirstAtDepth { depth: 1 },
            },
            regex: None,
        }],
    }
}

/// The short label of one column, from the view's heading generator
/// evaluated against that column's stored declaration.
///
/// `None` when the column has no declaration, when the declaration does
/// not parse, or when the generator selects nothing in it — each of
/// which leaves the caller to fall back to the column's own id, so a
/// column is never unlabelled.
pub fn column_label(
    conn: &impl crate::Reads,
    view_id: ViewId,
    col_id: &str,
    generator: &crate::config::LabelGenerator,
) -> Result<Option<String>, IrError> {
    let conn = crate::handle::conn(conn);
    let decl: Option<String> = conn
        .query_row(
            "SELECT decl_json FROM driven_column_meta WHERE view_id = ?1 AND col_id = ?2",
            params![view_id.0, col_id],
            |r| r.get(0),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })?;
    let Some(decl) = decl else {
        return Ok(None);
    };
    let Some(ctx) = crate::ir::declaration_context::read_declaration(&decl) else {
        return Ok(None);
    };
    let label = crate::processing::label_generator::evaluate(generator, &ctx);
    Ok((!label.trim().is_empty()).then(|| label.trim().to_string()))
}

/// A window's own declared columns, in `@domains` order.
fn window_columns(conn: &Connection, view_id: ViewId, window_id: &str) -> Result<Vec<(String, i64)>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT col_id, sort_index FROM driven_column \
         WHERE view_id = ?1 AND window_id = ?2 ORDER BY sort_index",
    )?;
    let rows = stmt.query_map(params![view_id.0, window_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Read the window at `position_idx` in declared order.
///
/// `Ok(None)` when the view has no window there — an empty driving
/// file, or a position past the end. The caller renders an empty view
/// rather than erroring.
pub fn read_window(
    conn: &impl crate::Reads,
    view_id: ViewId,
    position_idx: usize,
) -> Result<Option<DrivenWindow>, IrError> {
    let conn = crate::handle::conn(conn);
    let window_id: Option<String> = conn
        .query_row(
            "SELECT window_id FROM driven_window WHERE view_id = ?1 \
             ORDER BY window_idx, window_id LIMIT 1 OFFSET ?2",
            params![view_id.0, position_idx as i64],
            |r| r.get(0),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })?;
    let Some(window_id) = window_id else {
        return Ok(None);
    };

    let declared = window_columns(conn, view_id, &window_id)?;

    // The axis to paint on, and where each of its columns takes its
    // cell from in this window.
    let columns: Vec<DrivenColumn> = match resolve_column_axis(conn, view_id)? {
        ColumnAxis::PerWindow => declared
            .iter()
            .map(|(col_id, sort_index)| DrivenColumn { col_id: col_id.clone(), source_col_idx: Some(*sort_index) })
            .collect(),
        ColumnAxis::Union => {
            let here: HashMap<&str, i64> = declared.iter().map(|(id, idx)| (id.as_str(), *idx)).collect();
            union_axis(conn, view_id)?
                .into_iter()
                .map(|col_id| DrivenColumn { source_col_idx: here.get(col_id.as_str()).copied(), col_id })
                .collect()
        }
    };

    // Every cell of the window, keyed by its position in the window's
    // own `@domains` order — which is what `col_idx` means (see the
    // `driven_cell` DDL). One query for the window, not one per cell.
    let mut stmt = conn.prepare(
        "SELECT alignment_idx, alignment_id, col_idx, node_id FROM driven_cell \
         WHERE view_id = ?1 AND window_id = ?2 ORDER BY alignment_idx, col_idx",
    )?;
    // The window's alignments, in declaration order. Read from
    // `driven_alignment` rather than derived from the cells below, because
    // an alignment need not have any: a `<ptr>` with nothing to point at
    // declares a locus and paints an empty band, and building the list
    // from cells would drop it from the window entirely.
    let mut by_alignment: Vec<Alignment> = {
        let mut stmt = conn.prepare(
            "SELECT alignment_idx, alignment_id, kind, type FROM driven_alignment \
             WHERE view_id = ?1 AND window_id = ?2 ORDER BY alignment_idx",
        )?;
        let rows = stmt.query_map(params![view_id.0, &window_id], |r| {
            Ok(Alignment {
                alignment_idx: r.get(0)?,
                alignment_id: r.get(1)?,
                alignment_kind: r.get(2)?,
                alignment_type: r.get(3)?,
                cells: Vec::new(),
            })
        })?;
        rows.collect::<Result<_, _>>()?
    };

    let mut cells_at: HashMap<(i64, i64), Option<NodeId>> = HashMap::new();
    let rows = stmt.query_map(params![view_id.0, &window_id], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(2)?, r.get::<_, Option<i64>>(3)?))
    })?;
    for row in rows {
        let (alignment_idx, col_idx, node_id) = row?;
        cells_at.insert((alignment_idx, col_idx), node_id.map(NodeId));
    }

    // Place each alignment's cells on the axis. A column this window
    // does not declare has no source position, so it paints empty.
    for alignment in &mut by_alignment {
        alignment.cells = columns
            .iter()
            .enumerate()
            .map(|(axis_idx, column)| DrivenCell {
                col_id: column.col_id.clone(),
                col_idx: axis_idx as i64,
                node_id: column
                    .source_col_idx
                    .and_then(|src| cells_at.get(&(alignment.alignment_idx, src)).copied())
                    .flatten(),
            })
            .collect();
    }

    Ok(Some(DrivenWindow { window_id, columns, alignments: by_alignment }))
}

/// The position of the window declared as `window_id`, or `None` when
/// the view declares no such window.
///
/// The address a reader links to is the driving file's own
/// `<linkGrp xml:id>`, not a position: a regenerated file that inserts
/// a window shifts every position after it, while an id stays put. The
/// position is what the renderer pages by, so this is the one place
/// the two meet.
pub fn window_position(conn: &Connection, view_id: ViewId, window_id: &str) -> Result<Option<usize>, IrError> {
    // An unknown id makes the subqueries below NULL, every comparison
    // NULL, and the count 0 — the same answer as "the first window".
    // So existence is established first; nothing else here can report
    // an absent window.
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM driven_window WHERE view_id = ?1 AND window_id = ?2",
        params![view_id.0, window_id],
        |r| r.get(0),
    )?;
    if exists == 0 {
        return Ok(None);
    }

    // How many windows sort before it, under the `(window_idx,
    // window_id)` order `read_window` pages by — which is its
    // position.
    let before: i64 = conn.query_row(
        "SELECT COUNT(*) FROM driven_window w \
         WHERE w.view_id = ?1 AND ( \
             w.window_idx < (SELECT window_idx FROM driven_window \
                             WHERE view_id = ?1 AND window_id = ?2) \
             OR (w.window_idx = (SELECT window_idx FROM driven_window \
                                 WHERE view_id = ?1 AND window_id = ?2) \
                 AND w.window_id < ?2) \
         )",
        params![view_id.0, window_id],
        |r| r.get(0),
    )?;
    Ok(Some(before as usize))
}

/// One window of a `file_driven` view, as its unit list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrivenWindowEntry {
    /// The declared `<linkGrp>` id.
    pub window_id: String,
    /// The declared `@n`, or the id when there is none or it is blank.
    pub label: String,
}

/// Every window of a `file_driven` view, in declared order.
///
/// The driving file states both the order (`window_idx`) and the label
/// (`@n` on the `<linkGrp>`), so there is no operator state to merge in.
pub fn list_driven_windows_ordered(
    conn: &impl crate::Reads,
    view_id: ViewId,
) -> Result<Vec<DrivenWindowEntry>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare(
        "SELECT window_id, label FROM driven_window \
             WHERE view_id = ?1 ORDER BY window_idx, window_id",
    )?;
    let rows = stmt.query_map(params![view_id.0], |r| {
        let window_id: String = r.get(0)?;
        let label: Option<String> = r.get(1)?;
        let label = label.filter(|l| !l.trim().is_empty()).unwrap_or_else(|| window_id.clone());
        Ok(DrivenWindowEntry { label, window_id })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// A resolved cell's node extent, `[doc_order, subtree_end]`, and its window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellExtent {
    pub start: i64,
    pub end: i64,
    pub window_id: String,
}

/// The cell extents of a view, by the source file of the cell's node.
pub type CellExtentsByFile = HashMap<SourceFileId, Vec<CellExtent>>;

/// Every resolved cell of the view, as the extent of its node.
///
/// A window holds a node whose `doc_order` lies in one of its cells'
/// `[doc_order, subtree_end]`. Unresolved cells contribute nothing.
pub fn cell_extents_by_file(conn: &impl crate::Reads, view_id: ViewId) -> Result<CellExtentsByFile, IrError> {
    let conn = crate::handle::conn(conn);
    let mut stmt = conn.prepare(
        "SELECT n.source_file_id, n.doc_order, n.subtree_end, c.window_id \
         FROM driven_cell c JOIN nodes n ON n.id = c.node_id WHERE c.view_id = ?1",
    )?;
    let mut rows = stmt.query(params![view_id.0])?;
    let mut by_file = CellExtentsByFile::new();
    while let Some(r) = rows.next()? {
        by_file.entry(SourceFileId(r.get(0)?)).or_default().push(CellExtent {
            start: r.get(1)?,
            end: r.get(2)?,
            window_id: r.get(3)?,
        });
    }
    Ok(by_file)
}
