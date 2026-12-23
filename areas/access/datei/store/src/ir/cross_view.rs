//! Node → unit lookup within one view. The placement rules are on
//! [`unit_positions_for_nodes`] and [`holding_units_with_extents`].

use std::collections::{HashMap, HashSet};

pub use datei_core::ir::cross_view::*;
use rusqlite::{params, OptionalExtension};

use super::db::IrDb;
use super::driven_grid_read::CellExtent;
use super::error::IrError;
use super::types::{NodeId, SourceFileId, ViewId};
use super::view_config::{resolve_chunking, Chunking};
use super::{driven_grid_read, presence};

/// Locate the unit holding a `durable_id`, within one view.
///
/// A free function over `&Connection` so the read-only presenter can call
/// it through `ReadDb::with_read_conn`.
///
/// The view is an **input**, never inferred: a citation must resolve to the
/// same text every time.
///
/// Returns the unit's position in the user-visible order: in a chunked
/// view `chunk_orders.order_index` (the `{n}` of a `/chunk/{n}` URL), in
/// a `file_driven` view the window's position (see
/// [`holding_units_with_extents`]). `Ok(None)` when the id is unknown to
/// this project, or is known but no unit of this view holds it.
///
/// Resolving to a unit does not promise the element is *rendered* there.
/// A chunk's extent covers the whole file including `teiHeader`, while
/// which elements reach the DOM is decided by the slot pickers at render
/// time. So an id can resolve and still have no anchor on the page — that
/// is accepted silently rather than running slot resolution here.
///
/// A `file_driven` view answers the lowest window holding the node. A
/// chunked view answers the earliest (in reading order) of the chunks
/// that RENDER the node: its positional chunk (see
/// [`unit_positions_for_nodes`]) unioned with any chunk a
/// page-setup slot relocates it into. A relocated node may also render in
/// its positional chunk (via the main slot), so relocation augments,
/// never replaces, the positional result; the minimum `order_index` of
/// the union is "first in reading order".
pub fn find_unit_for_durable_id(
    conn: &rusqlite::Connection,
    view_id: ViewId,
    durable_id: &str,
) -> Result<Option<usize>, IrError> {
    // At most one node project-wide: `durable_id` is UNIQUE per file and
    // carries its own file token. Served by `idx_nodes_durable_id`.
    let node: Option<(i64, i64, i64, i64)> = conn
        .query_row(
            "SELECT id, source_file_id, doc_order, subtree_end FROM nodes WHERE durable_id = ?1",
            params![durable_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((node_id, source_file_id, doc_order, subtree_end)) = node else {
        // Report to the log, show the reader nothing. A URL naming an
        // id this project does not have is indistinguishable from a
        // working one, which is accepted.
        tracing::warn!(
            durable_id = %durable_id,
            view_id = view_id.0,
            "durable id does not resolve in this project"
        );
        return Ok(None);
    };

    let target = NodeTarget {
        node_id: NodeId(node_id),
        source_file_id: SourceFileId(source_file_id),
        doc_order,
        subtree_end,
    };
    Ok(unit_positions_for_nodes(conn, view_id, &[target])?
        .get(&target.node_id)
        .copied())
}

/// The [`NodeTarget`] of each of `nodes` that exists.
pub fn node_targets_bulk(conn: &impl crate::Reads, nodes: &[NodeId]) -> Result<HashMap<NodeId, NodeTarget>, IrError> {
    let conn = crate::handle::conn(conn);
    let mut out = HashMap::new();
    for batch in nodes.chunks(super::query::IN_CLAUSE_CHUNK) {
        let mut stmt = conn.prepare(&format!(
            "SELECT id, source_file_id, doc_order, subtree_end FROM nodes WHERE id IN ({})",
            super::query::name_placeholders(batch.len())
        ))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(batch.iter().map(|n| n.0)), |r| {
            Ok(NodeTarget {
                node_id: NodeId(r.get(0)?),
                source_file_id: SourceFileId(r.get(1)?),
                doc_order: r.get(2)?,
                subtree_end: r.get(3)?,
            })
        })?;
        for row in rows {
            let target = row?;
            out.insert(target.node_id, target);
        }
    }
    Ok(out)
}

/// Most node ids bound into one relocation query, under SQLite's
/// variable limit.
const RELOCATION_BATCH: usize = 500;

/// One extent of a unit in a source file (a chunk, or a window's cell),
/// with the unit's position in the view.
struct Extent {
    start: i64,
    end: i64,
    order_index: usize,
}

/// The unit position of every target in one view, answering what
/// [`find_unit_for_durable_id`] answers for one node, from a fixed number
/// of queries however many targets there are.
///
/// In a `split` view a node resolves to the lowest display position among
/// the chunk extents overlapping `[first leaf, subtree_end]`, the units in
/// which it is present: split extents tile the file and every boundary node
/// holds a leaf, so an overlapping extent contains the first leaf or starts
/// at a boundary inside the node. In every other chunked view the node
/// resolves to the extent enclosing its start tag. The relocation union
/// (lower position wins) applies in both. In a `file_driven` view a node
/// resolves to the lowest window holding it, with no relocation union:
/// relocation rows hold chunk positions, which are not window positions.
///
/// Targets that resolve to no unit are absent from the map.
pub fn unit_positions_for_nodes(
    conn: &rusqlite::Connection,
    view_id: ViewId,
    targets: &[NodeTarget],
) -> Result<HashMap<NodeId, usize>, IrError> {
    unit_positions_with_extents(conn, view_id, targets, &mut UnitExtents::default())
}

/// [`unit_positions_for_nodes`], reading through `extents` the unit
/// extents it does not yet hold.
pub fn unit_positions_with_extents(
    conn: &impl crate::Reads,
    view_id: ViewId,
    targets: &[NodeTarget],
    extents: &mut UnitExtents,
) -> Result<HashMap<NodeId, usize>, IrError> {
    let conn = crate::handle::conn(conn);
    use super::view_config::UnitModel;
    if targets.is_empty() {
        return Ok(HashMap::new());
    }
    match super::view_config::resolve_unit_model(conn, view_id)? {
        UnitModel::DrivenWindows => Ok(held_by_windows(conn, view_id, targets, extents)?
            .into_iter()
            .filter_map(|(node, units)| units.first().map(|&unit| (node, unit)))
            .collect()),
        UnitModel::Whole => {
            let bound: HashSet<SourceFileId> = super::view_files::list_bindings(conn, view_id)?
                .into_iter()
                .filter(|b| b.kind == super::view_files::ViewFileKind::Tei)
                .map(|b| b.source_file_id)
                .collect();
            Ok(targets
                .iter()
                .filter(|t| bound.contains(&t.source_file_id))
                .map(|t| (t.node_id, 0))
                .collect())
        }
        UnitModel::Chunks => {
            extents.read(conn, view_id, targets)?;
            let split = matches!(resolve_chunking(conn, view_id)?, Chunking::Split);
            let first_leaf: HashMap<NodeId, i64> = if split {
                let all: Vec<(NodeId, SourceFileId, i64)> =
                    targets.iter().map(|t| (t.node_id, t.source_file_id, t.doc_order)).collect();
                presence::first_leaves(conn, &all)?
            } else {
                HashMap::new()
            };
            let mut positions: HashMap<NodeId, usize> = HashMap::new();
            for t in targets {
                let (lo, hi) = if split {
                    (first_leaf[&t.node_id], t.subtree_end)
                } else {
                    (t.doc_order, t.doc_order)
                };
                if let Some(found) = extents
                    .files
                    .get(&(view_id, t.source_file_id))
                    .and_then(|file| file.min_order_overlapping(lo, hi))
                {
                    positions.insert(t.node_id, found);
                }
            }

            let ids: Vec<i64> = targets.iter().map(|t| t.node_id.0).collect();
            for batch in ids.chunks(RELOCATION_BATCH) {
                let mut stmt = conn.prepare_cached(&format!(
                    "SELECT node_id, MIN(chunk_index) FROM slot_relocation_membership \
                     WHERE view_id = ? AND node_id IN ({}) GROUP BY node_id",
                    super::query::name_placeholders(batch.len())
                ))?;
                let bound = std::iter::once(view_id.0).chain(batch.iter().copied());
                let rows = stmt.query_map(rusqlite::params_from_iter(bound), |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
                })?;
                for row in rows {
                    let (node, chunk_index) = row?;
                    let chunk_index = to_position(chunk_index)?;
                    positions
                        .entry(NodeId(node))
                        .and_modify(|p| *p = (*p).min(chunk_index))
                        .or_insert(chunk_index);
                }
            }
            Ok(positions)
        }
    }
}

/// Every unit of one view holding each target, in display order. Targets
/// no unit holds are absent from the map.
///
/// A window of a `file_driven` view holds a node whose start tag lies in
/// the subtree of a node one of its cells resolves to, as
/// [`cell_extents_by_file`](super::driven_grid_read::cell_extents_by_file)
/// defines it, and its position is its index in
/// [`list_driven_windows_ordered`](super::driven_grid_read::list_driven_windows_ordered).
/// Any other view holds a node in the one unit
/// [`unit_positions_with_extents`] places it in.
pub fn holding_units_with_extents(
    conn: &impl crate::Reads,
    view_id: ViewId,
    targets: &[NodeTarget],
    extents: &mut UnitExtents,
) -> Result<HashMap<NodeId, Vec<usize>>, IrError> {
    let conn = crate::handle::conn(conn);
    use super::view_config::UnitModel;
    if targets.is_empty() {
        return Ok(HashMap::new());
    }
    match super::view_config::resolve_unit_model(conn, view_id)? {
        UnitModel::DrivenWindows => held_by_windows(conn, view_id, targets, extents),
        UnitModel::Whole | UnitModel::Chunks => Ok(unit_positions_with_extents(conn, view_id, targets, extents)?
            .into_iter()
            .map(|(node, unit)| (node, vec![unit]))
            .collect()),
    }
}

/// The windows of a `file_driven` view holding each target, in window
/// order; see [`holding_units_with_extents`].
fn held_by_windows(
    conn: &rusqlite::Connection,
    view_id: ViewId,
    targets: &[NodeTarget],
    extents: &mut UnitExtents,
) -> Result<HashMap<NodeId, Vec<usize>>, IrError> {
    extents.read_windows(conn, view_id)?;
    Ok(targets
        .iter()
        .filter_map(|t| {
            let file = extents.files.get(&(view_id, t.source_file_id))?;
            let units = file.orders_overlapping(t.doc_order, t.doc_order);
            (!units.is_empty()).then_some((t.node_id, units))
        })
        .collect())
}

/// `chunk_orders.order_index` is a non-negative position, so the
/// conversion cannot fail — and a silent fallback would serve a
/// different chunk than the URL names.
fn to_position(order_index: i64) -> Result<usize, IrError> {
    usize::try_from(order_index).map_err(|_| IrError::Invariant("chunk_orders.order_index must be non-negative"))
}

/// The extents of the display units read so far, per view and source file,
/// so that placing nodes in a view again reads only what was not read
/// before.
#[derive(Default)]
pub struct UnitExtents {
    files: HashMap<(ViewId, SourceFileId), FileExtents>,
    /// The `file_driven` views whose cells are held, for every file at once.
    windowed: HashSet<ViewId>,
}

impl UnitExtents {
    /// Reads the view's extents in the targets' files not yet held; a file
    /// without extents in the view is held empty.
    fn read(&mut self, conn: &rusqlite::Connection, view_id: ViewId, targets: &[NodeTarget]) -> Result<(), IrError> {
        let mut missing: Vec<SourceFileId> = targets
            .iter()
            .map(|t| t.source_file_id)
            .filter(|f| !self.files.contains_key(&(view_id, *f)))
            .collect();
        missing.sort_unstable_by_key(|f| f.0);
        missing.dedup();
        let mut read = chunk_extents_by_file(conn, view_id, &missing)?;
        for file in missing {
            let extents = read.remove(&file).unwrap_or_default();
            self.files.insert((view_id, file), extents);
        }
        Ok(())
    }

    /// Reads a `file_driven` view's cell extents in every file, unless
    /// held; a file without cells has no entry.
    fn read_windows(&mut self, conn: &rusqlite::Connection, view_id: ViewId) -> Result<(), IrError> {
        if self.windowed.contains(&view_id) {
            return Ok(());
        }
        let positions: HashMap<String, usize> = driven_grid_read::list_driven_windows_ordered(conn, view_id)?
            .into_iter()
            .enumerate()
            .map(|(position, window)| (window.window_id, position))
            .collect();
        for (file, cells) in driven_grid_read::cell_extents_by_file(conn, view_id)? {
            let extents = cells
                .into_iter()
                .map(|CellExtent { start, end, window_id }| {
                    let order_index = *positions
                        .get(&window_id)
                        .ok_or(IrError::Invariant("a driven_cell must belong to a driven_window"))?;
                    Ok(Extent { start, end, order_index })
                })
                .collect::<Result<Vec<_>, IrError>>()?;
            self.files.insert((view_id, file), FileExtents::new(extents));
        }
        self.windowed.insert(view_id);
        Ok(())
    }
}

/// A file's unit extents sorted by start, with the running maximum of
/// their ends.
#[derive(Default)]
struct FileExtents {
    extents: Vec<Extent>,
    /// `max_end[i]` is the largest `end` among `extents[..=i]`.
    max_end: Vec<i64>,
}

impl FileExtents {
    fn new(mut extents: Vec<Extent>) -> Self {
        extents.sort_by_key(|e| e.start);
        let mut running = i64::MIN;
        let max_end = extents
            .iter()
            .map(|e| {
                running = running.max(e.end);
                running
            })
            .collect();
        FileExtents { extents, max_end }
    }

    /// The smallest `order_index` among extents overlapping `[lo, hi]`.
    fn min_order_overlapping(&self, lo: i64, hi: i64) -> Option<usize> {
        self.overlapping(lo, hi).map(|e| e.order_index).min()
    }

    /// Every `order_index` among extents overlapping `[lo, hi]`, ascending,
    /// each once.
    fn orders_overlapping(&self, lo: i64, hi: i64) -> Vec<usize> {
        let mut orders: Vec<usize> = self.overlapping(lo, hi).map(|e| e.order_index).collect();
        orders.sort_unstable();
        orders.dedup();
        orders
    }

    /// The extents overlapping `[lo, hi]`.
    ///
    /// Extents may nest or overlap, so an extent starting later can end
    /// earlier than one before it: every extent starting at or before `hi`
    /// is checked, walking back until the running maximum end shows no
    /// earlier extent can still reach `lo`.
    fn overlapping(&self, lo: i64, hi: i64) -> impl Iterator<Item = &Extent> {
        let upto = self.extents.partition_point(|e| e.start <= hi);
        self.extents[..upto]
            .iter()
            .zip(&self.max_end[..upto])
            .rev()
            .take_while(move |(_, max_end)| **max_end >= lo)
            .filter(move |(e, _)| e.end >= lo)
            .map(|(e, _)| e)
    }
}

/// The chunk extents of the view in `files`, grouped by source file.
fn chunk_extents_by_file(
    conn: &rusqlite::Connection,
    view_id: ViewId,
    files: &[SourceFileId],
) -> Result<HashMap<SourceFileId, FileExtents>, IrError> {
    let mut by_file: HashMap<SourceFileId, Vec<Extent>> = HashMap::new();
    for batch in files.chunks(super::query::IN_CLAUSE_CHUNK) {
        let mut stmt = conn.prepare(&format!(
            "SELECT root_n.source_file_id, root_n.doc_order, rm.doc_order_end, co.order_index \
             FROM route_map rm \
             JOIN nodes root_n ON root_n.id = rm.root_node_id \
             INNER JOIN chunk_orders co \
               ON co.view_id = rm.view_id AND co.root_node_id = rm.root_node_id \
             WHERE rm.view_id = ? AND root_n.source_file_id IN ({})",
            super::query::name_placeholders(batch.len())
        ))?;
        let bound = std::iter::once(view_id.0).chain(batch.iter().map(|f| f.0));
        let rows = stmt.query_map(rusqlite::params_from_iter(bound), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        for row in rows {
            let (file, start, end, order_index) = row?;
            by_file.entry(SourceFileId(file)).or_default().push(Extent {
                start,
                end,
                order_index: to_position(order_index)?,
            });
        }
    }
    Ok(by_file
        .into_iter()
        .map(|(file, extents)| (file, FileExtents::new(extents)))
        .collect())
}

impl IrDb {
    /// [`find_unit_for_durable_id`] for callers holding an [`IrDb`].
    pub fn resolve_durable_id(&self, view_id: ViewId, durable_id: &str) -> Result<Option<usize>, IrError> {
        find_unit_for_durable_id(self.conn(), view_id, durable_id)
    }
}
