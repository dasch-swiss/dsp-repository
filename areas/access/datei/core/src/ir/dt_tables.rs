//! Typed accessors over the DaTEI Table definition tables:
//! `dt_tables`, `dt_rows`, and `dt_cells`.
//!
//! # Concept
//!
//! A DaTEI Table is a declarative template for the rule-based painter:
//! a scope (file set + containment path + chunk restriction) plus an
//! ordered list of rows (rules), each with an ordered list of cells
//! (fields). The `dt_tables` row is the stable identity a page-setup
//! slot references (`page_setup_slots.dt_table_id`); the rows and
//! cells beneath it are **replaced wholesale** on every
//! [`save_definition`] — the save unit is the whole definition, so
//! row/cell ids are not stable and nothing outside this module may
//! hold on to them.
//!
//! Row order (`sort_index`) is semantic: it is the same-node firing
//! tiebreak of the printer's event stream. Cell order is the emission
//! order within a firing.
//!
//! # Scope of this module
//!
//! Storage only — table I/O plus the storage invariants:
//!
//! - Table names are unique per view; row names are unique per table.
//! - Names are their own CSS class tokens (`datei-table-{name}`, `datei-table-row-{name}`) and must
//!   satisfy [`crate::ir::page_setup::validate_name`], the one name rule.
//!
//! Expression *content* (filter JSON, condition text, value JSON) is
//! opaque here — validated by the save handlers, evaluated by the
//! printer. All mutators take `&Connection` so callers can wrap them
//! in a `LifecycleTx`.

use serde::{Deserialize, Serialize};

/// One row of a table definition, as saved and read back — the
/// definition is the wire shape ("wire = storage"), so this type
/// serialises straight onto the API and no parallel row type exists to
/// drift from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DtRowDef {
    pub name: String,
    pub picker_element: String,
    /// Optional JSON array of `{attr, op, value?}` predicates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_json: Option<String>,
    /// Display condition (raw CEL-subset text).
    pub condition: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_json: Option<String>,
    /// Optional nesting depth, 1 or more. Set on every row of a table
    /// or on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i64>,
    #[serde(default)]
    pub cells: Vec<DtCellDef>,
}

/// One cell of a row definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DtCellDef {
    /// Display condition (raw CEL-subset text).
    pub condition: String,
    /// Optional JSON array of value parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_json: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_json: Option<String>,
}

/// A full table definition: the table-level fields plus every row and
/// cell, in order. [`save_definition`] persists exactly this shape and
/// [`get_definition`] returns it unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DtTableDef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub containment_path: Option<String>,
    /// Optional JSON array of `source_file_id`s; `None` = all TEI
    /// files bound to the view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_ids_json: Option<String>,
    pub restrict_to_current_chunk: bool,
    pub condition: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_json: Option<String>,
    #[serde(default)]
    pub rows: Vec<DtRowDef>,
}
