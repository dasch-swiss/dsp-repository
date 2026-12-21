//! What a loaded driving file declared, and how it resolved — the
//! read a caller shows for a driving file.
//!
//! One read per page rather than one per figure: the report shows the
//! whole ledger at once, and the arithmetic only checks out if every
//! number comes from the same snapshot.

use std::collections::HashMap;

use rusqlite::{params, Connection};

use super::driving_file::{get_registry, DrivingFileRow, SkippedConstruct};
use super::view_config::ColumnAxis;
use super::{IrError, ViewId};

/// How the declared cells resolved.
///
/// `resolved + absent + unresolved == cells` always. The report states
/// that sum: it is what makes the ledger checkable rather than merely
/// readable, and it is how a resolver that lost pointers is caught.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ledger {
    pub cells: i64,
    /// Pointers that reached a node.
    pub resolved: i64,
    /// Declared absences — the driving file stating this witness has
    /// nothing here. Neither success nor failure.
    pub absent: i64,
    /// Failures by reason, in the reason's own order.
    pub unresolved: Vec<(String, i64)>,
}

impl Ledger {
    pub fn unresolved_total(&self) -> i64 {
        self.unresolved.iter().map(|(_, n)| n).sum()
    }

    /// Whether the three groups account for every declared cell.
    pub fn balances(&self) -> bool {
        self.resolved + self.absent + self.unresolved_total() == self.cells
    }
}

/// One witness the driving file names, and what the view knows of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Witness {
    /// The declared `@xml:id`, which is also the axis column id.
    pub col_id: String,
    /// Position on the view's axis, or `None` for a file the driving
    /// file points at that the view does not bind — it occupies no
    /// column.
    pub col_index: Option<i64>,
    /// What the view's heading generator reads from the `<witness>`
    /// declaration, falling back to the id. The same label the column
    /// ruler shows.
    pub label: String,
    /// Unresolved pointers targeting this column.
    pub unresolved: i64,
}

/// One entry of the alignment inventory: what a file declared, and how
/// many of them.
///
/// Keyed by both halves, because the two answer different questions.
/// `type` is the generator's vocabulary for what an alignment *means*
/// and is `None` when the file declares none; `kind` is which element
/// *wrote* it. A file may carry `type="header"` on both a `<link>` and
/// a `<ptr>`, and an operator writing a guard needs to see them as two
/// entries — one is a correspondence across witnesses, the other a
/// single node assembled into the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlignmentKindType {
    /// `"link"` or `"ptr"`.
    pub kind: String,
    pub declared_type: Option<String>,
    pub count: i64,
}

/// Everything the report holds about one view's driving file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrivingFileReport {
    pub registry: DrivingFileRow,
    pub windows: i64,
    pub columns: i64,
    pub rows: i64,
    pub ledger: Ledger,
    pub witnesses: Vec<Witness>,
    /// Alignments per declared `<link @type>`, the type's own order,
    /// with untyped ones last under `None`.
    ///
    /// The operator's first question of a new driving file is what
    /// kinds of thing it aligned — and a band definition selects on
    /// exactly this, so the inventory is what makes the design
    /// surface addressable rather than guesswork.
    pub alignment_types: Vec<AlignmentKindType>,
    /// What the last load could not store. A window whose children
    /// were all unread pages as empty, so without this the operator
    /// cannot tell a broken generator from a deliberately empty
    /// window.
    pub skipped: Vec<SkippedConstruct>,
}

/// Read the report, or `None` when no driving file is loaded.
/// What the band designer needs of a loaded driving file: the axis it
/// paints across, the types its guards select on, and the hash those
/// are a reading of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandDesignerContext {
    /// Declared witnesses, for the tile strip and the column ruler.
    pub witnesses: Vec<Witness>,
    /// Declared `<link @type>` values with their counts — the list an
    /// operator writes guards against.
    pub alignment_types: Vec<AlignmentKindType>,
    /// The loaded file's content hash. A match count is a reading of
    /// *this* generation, so the surface shows the hash beside its
    /// counts and blanks them when a re-load changes it.
    pub content_hash: String,
}

/// The band designer's slice of the report.
///
/// Deliberately **not** [`read`]: that walks every cell of the view to
/// build the ledger — 112 ms on the Bibles corpus (930 windows, 139,008
/// cells) — and the designer uses none of it. This reads the two lists
/// it does use, which are the witness declarations and a grouped count.
pub fn read_band_designer_context(conn: &Connection, view_id: ViewId) -> Result<Option<BandDesignerContext>, IrError> {
    let Some(registry) = get_registry(conn, view_id)? else {
        return Ok(None);
    };
    Ok(Some(BandDesignerContext {
        witnesses: witnesses(conn, view_id)?,
        alignment_types: alignment_types(conn, view_id)?,
        content_hash: registry.content_hash,
    }))
}

pub fn read(conn: &Connection, view_id: ViewId) -> Result<Option<DrivingFileReport>, IrError> {
    let Some(registry) = get_registry(conn, view_id)? else {
        return Ok(None);
    };

    let count = |sql: &str| -> Result<i64, IrError> { Ok(conn.query_row(sql, params![view_id.0], |r| r.get(0))?) };

    let windows = count("SELECT COUNT(*) FROM driven_window WHERE view_id = ?1")?;
    let columns = count("SELECT COUNT(DISTINCT col_id) FROM driven_column WHERE view_id = ?1")?;
    // A row is one `<link>`, which is one (window, row) pair — the
    // cells of one row share it.
    let rows = count(
        "SELECT COUNT(*) FROM (SELECT 1 FROM driven_cell WHERE view_id = ?1 \
         GROUP BY window_id, alignment_idx)",
    )?;

    let cells = count("SELECT COUNT(*) FROM driven_cell WHERE view_id = ?1")?;
    let resolved = count("SELECT COUNT(*) FROM driven_cell WHERE view_id = ?1 AND node_id IS NOT NULL")?;
    // A declared absence resolves to nothing on purpose: no node, and
    // no reason, because nothing failed.
    let absent = count(
        "SELECT COUNT(*) FROM driven_cell WHERE view_id = ?1 \
         AND node_id IS NULL AND unresolved_reason IS NULL",
    )?;

    let mut stmt = conn.prepare(
        "SELECT unresolved_reason, COUNT(*) FROM driven_cell \
         WHERE view_id = ?1 AND unresolved_reason IS NOT NULL \
         GROUP BY unresolved_reason ORDER BY unresolved_reason",
    )?;
    let unresolved: Vec<(String, i64)> = stmt
        .query_map(params![view_id.0], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;

    Ok(Some(DrivingFileReport {
        registry,
        windows,
        columns,
        rows,
        ledger: Ledger { cells, resolved, absent, unresolved },
        witnesses: witnesses(conn, view_id)?,
        alignment_types: alignment_types(conn, view_id)?,
        skipped: super::driving_file::get_skips(conn, view_id)?,
    }))
}

/// How many alignments the file declared of each type.
///
/// Untyped alignments sort last: a file that declares none is not a
/// deficiency, but a file that declares some *and* leaves others bare
/// has a gap worth seeing at the end of the list.
fn alignment_types(conn: &Connection, view_id: ViewId) -> Result<Vec<AlignmentKindType>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT kind, type, COUNT(*) FROM driven_alignment WHERE view_id = ?1 \
         GROUP BY kind, type ORDER BY kind, type IS NULL, type",
    )?;
    let rows = stmt.query_map(params![view_id.0], |r| {
        Ok(AlignmentKindType { kind: r.get(0)?, declared_type: r.get(1)?, count: r.get(2)? })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// The declared witnesses, axis columns first in axis order, then any
/// the driving file names without the view binding them.
///
/// The axis positions come from
/// [`driven_grid_read::union_axis`](super::driven_grid_read::union_axis) —
/// the same function the renderer pages by — rather than being
/// re-derived here. Two computations of "which column is this" drift
/// the moment a driving file declares its witnesses in a different
/// order in different windows, and the whole point of this table is
/// to tell the operator which column a witness actually occupies.
///
/// Under [`ColumnAxis::PerWindow`] there is no view-wide axis, so no
/// witness carries a position: each window is its own width, and a
/// single number would name a column that exists in some windows and
/// not others.
fn witnesses(conn: &Connection, view_id: ViewId) -> Result<Vec<Witness>, IrError> {
    // The axis the renderer pages by, so a position shown here is the
    // position painted. Empty under `PerWindow`, where no view-wide
    // axis exists.
    let axis: HashMap<String, i64> = match super::view_config::resolve_column_axis(conn, view_id)? {
        ColumnAxis::Union => super::driven_grid_read::union_axis(conn, view_id)?
            .into_iter()
            .enumerate()
            .map(|(i, col_id)| (col_id, i as i64))
            .collect(),
        ColumnAxis::PerWindow => HashMap::new(),
    };

    // Unresolved pointers per declared witness. A witness occupies one
    // `@domains` position per window it appears in, and `driven_cell`'s
    // `col_idx` is that window's own position — so the join is per
    // (window, position) and the sum is over exactly this witness's
    // cells. The fan-out is intended; a column added to this SELECT
    // would need its own aggregate rather than riding this one.
    let mut stmt = conn.prepare(
        "SELECT c.col_id, \
                COALESCE(SUM(CASE WHEN cell.unresolved_reason IS NOT NULL THEN 1 ELSE 0 END), 0) \
         FROM driven_column_meta c \
         LEFT JOIN driven_column sc \
                ON sc.view_id = c.view_id AND sc.col_id = c.col_id \
         LEFT JOIN driven_cell cell \
                ON cell.view_id = sc.view_id \
               AND cell.window_id = sc.window_id \
               AND cell.col_idx = sc.sort_index \
         WHERE c.view_id = ?1 \
         GROUP BY c.col_id",
    )?;
    let rows = stmt.query_map(params![view_id.0], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;

    // The same generator the printer uses, so the ledger and the page
    // cannot name a column differently.
    let generator = super::driven_grid_read::heading_generator(conn, view_id)?;
    let mut out = Vec::new();
    for row in rows {
        let (col_id, unresolved) = row?;
        out.push(Witness {
            col_index: axis.get(&col_id).copied(),
            label: super::driven_grid_read::column_label(conn, view_id, &col_id, &generator)?
                .unwrap_or_else(|| col_id.clone()),
            col_id,
            unresolved,
        });
    }
    // Axis order, then anything with no position — a witness the
    // driving file names but no window declares.
    out.sort_by(|a, b| {
        (a.col_index.is_none(), a.col_index, &a.col_id).cmp(&(b.col_index.is_none(), b.col_index, &b.col_id))
    });
    Ok(out)
}
