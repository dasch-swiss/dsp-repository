//! What the finder reads of a view: its units in display order and the
//! field values each holds, plus the narrow definition of each field.

use std::collections::HashMap;

use rusqlite::Connection;

use crate::ir::error::IrError;
use crate::ir::fields::FieldType;
use crate::ir::route::list_route_map_ordered;
use crate::ir::types::ViewId;
use crate::ir::{chunk_labels, view_config};

/// A field as the finder sees it: what is shown and offered, not where a
/// value is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinderField {
    pub id: String,
    pub name: String,
    pub kind: FieldType,
    /// A BCP 47 locale; present exactly for a text field that is filterable
    /// or sortable.
    pub collation: Option<String>,
    pub filterable: bool,
    pub sortable: bool,
    pub shown: bool,
}

/// One stored value of a unit; `num_lo` and `num_hi` as stored (`None` is an
/// open bound, and both are `None` for a text value).
#[derive(Debug, Clone, PartialEq)]
pub struct FieldRow {
    pub field_id: String,
    pub seq: i64,
    pub value: String,
    pub num_lo: Option<f64>,
    pub num_hi: Option<f64>,
}

/// A unit of the view.
#[derive(Debug, Clone, PartialEq)]
pub struct UnitRows {
    /// The unit's position in display order, as `/chunk/{n}` names it.
    pub n: usize,
    pub label: String,
    /// By field id, then `seq`.
    pub values: Vec<FieldRow>,
}

/// A view's units and values.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewRows {
    /// In display order.
    pub units: Vec<UnitRows>,
    /// No `field_meta` row: the values were never built.
    pub fields_missing: bool,
}

/// The view's field definitions in the narrow form the finder reads.
pub fn finder_fields(conn: &Connection, view_id: ViewId) -> Result<Vec<FinderField>, IrError> {
    Ok(view_config::resolve_finder_fields(conn, view_id)?
        .into_iter()
        .map(|def| FinderField {
            id: def.id,
            name: def.name,
            kind: def.field_type,
            collation: def.collation,
            filterable: def.filterable,
            sortable: def.sortable,
            shown: def.shown,
        })
        .collect())
}

/// The view's units in display order with their labels (`Chunk {n}` for a
/// unit without a stored label, n from 1) and stored field values.
pub fn read_view(conn: &Connection, view_id: ViewId) -> Result<ViewRows, IrError> {
    let chunks = list_route_map_ordered(conn, view_id)?;
    let labels = chunk_labels::ordered_labels(conn, view_id)?;
    let mut by_root: HashMap<i64, Vec<FieldRow>> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT root_node_id, field_id, seq, value, num_lo, num_hi FROM field_values \
         WHERE view_id = ?1 ORDER BY root_node_id, field_id, seq",
    )?;
    let rows = stmt.query_map([view_id.0], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            FieldRow {
                field_id: r.get(1)?,
                seq: r.get(2)?,
                value: r.get(3)?,
                num_lo: r.get(4)?,
                num_hi: r.get(5)?,
            },
        ))
    })?;
    for row in rows {
        let (root, row) = row?;
        by_root.entry(root).or_default().push(row);
    }
    let units = chunks
        .iter()
        .enumerate()
        .map(|(n, chunk)| UnitRows {
            n,
            label: labels[n].clone(),
            values: by_root.remove(&chunk.root_node_id.0).unwrap_or_default(),
        })
        .collect();
    let built: i64 = conn.query_row("SELECT COUNT(*) FROM field_meta", [], |r| r.get(0))?;
    Ok(ViewRows { units, fields_missing: built == 0 })
}
