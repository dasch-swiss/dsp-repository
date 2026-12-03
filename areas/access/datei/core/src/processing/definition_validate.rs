//! Whether a table or band definition may be persisted.
//!
//! A definition is a set of expressions — conditions, filter predicates,
//! value parts — plus the names that project into CSS class tokens.
//! Every check delegates to [`dt_condition`], [`dt_filter`],
//! [`dt_value`] or [`css_writer`]; this module decides only *where* a
//! finding sits, so a surface can mark the field that produced it.
//!
//! Both write paths call it: the authoring surface's `PUT`, and a
//! configuration document applied by `apply-config` or `restore`.
//!
//! An empty `filter_json`, `value_json` or `style_json` is an absent
//! one. TOML has no null, so clearing one writes `""`, and the printer
//! reads an unparseable blob as nothing — so blank is skipped rather
//! than parsed.
//!
//! [`DtFieldError`] and [`DrivenFieldError`] derive `Serialize` for the 422
//! body the authoring surface marks its inputs from; the CLI flattens
//! the same values through [`summarise`].

use dt_condition::ExprContext;
use serde::Serialize;

use crate::ir::driven_grid::DrivenGridDef;
use crate::ir::dt_tables::{DtCellDef, DtTableDef};
use crate::ir::page_setup::name_error;
use crate::processing::{css_writer, dt_condition, dt_filter, dt_value};

/// One validation finding, addressed by where it sits in the submitted
/// set: which table, which row, which cell, which field, and — for the
/// list-valued fields — which item.
#[derive(Debug, Clone, Serialize)]
pub struct DtFieldError {
    /// `table` | `row` | `cell`.
    pub scope: &'static str,
    /// Index of the table in the submitted set.
    pub table_index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell_index: Option<usize>,
    /// `condition` | `filter` | `value` | `level`.
    pub field: &'static str,
    /// Index within a list-valued field (predicate or value part).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_index: Option<usize>,
    pub message: String,
}

/// Every expression kind is checked by its own module, so the surface
/// and the printer are validated against one implementation: conditions
/// by [`dt_condition::validate`] in the context they occur in (a table
/// condition has no matched node, so `node.*` and `attr(…)` are
/// rejected there), filters by [`dt_filter::validate_filter`], and
/// value parts by [`dt_value::validate_value`].
pub fn dt_validate_tables(tables: &[DtTableDef]) -> Vec<DtFieldError> {
    let mut errors = Vec::new();

    // Names are validated here as well as in storage: they are the
    // `datei-table-*` class tokens the printer stamps and the composer selects
    // on, so a name that breaks the name rule — or repeats another
    // table's name — is a field-level mistake the authoring surface must
    // be able to mark, not an opaque save failure.
    let mut seen_table_names: Vec<&str> = Vec::new();
    for (ti, table) in tables.iter().enumerate() {
        if let Some(message) = name_error("table", &table.name) {
            errors.push(DtFieldError {
                scope: "table",
                table_index: ti,
                row_index: None,
                cell_index: None,
                field: "name",
                item_index: None,
                message,
            });
        } else if seen_table_names.contains(&table.name.as_str()) {
            errors.push(DtFieldError {
                scope: "table",
                table_index: ti,
                row_index: None,
                cell_index: None,
                field: "name",
                item_index: None,
                message: "name is used by another table".to_string(),
            });
        } else {
            seen_table_names.push(&table.name);
        }

        for message in style_json_findings_of(table.style_json.as_deref()) {
            errors.push(DtFieldError {
                scope: "table",
                table_index: ti,
                row_index: None,
                cell_index: None,
                field: "style",
                item_index: None,
                message,
            });
        }

        for e in dt_condition::validate(&table.condition, ExprContext::Table) {
            errors.push(DtFieldError {
                scope: "table",
                table_index: ti,
                row_index: None,
                cell_index: None,
                field: "condition",
                item_index: None,
                message: e.message,
            });
        }

        let some_row_has_level = table.rows.iter().any(|r| r.level.is_some());
        let mut seen_row_names: Vec<&str> = Vec::new();
        for (ri, row) in table.rows.iter().enumerate() {
            if let Some(message) = name_error("row", &row.name) {
                errors.push(DtFieldError {
                    scope: "row",
                    table_index: ti,
                    row_index: Some(ri),
                    cell_index: None,
                    field: "name",
                    item_index: None,
                    message,
                });
            } else if seen_row_names.contains(&row.name.as_str()) {
                errors.push(DtFieldError {
                    scope: "row",
                    table_index: ti,
                    row_index: Some(ri),
                    cell_index: None,
                    field: "name",
                    item_index: None,
                    message: "name is used by another row in this table".to_string(),
                });
            } else {
                seen_row_names.push(&row.name);
            }

            // A row needs a data-source element to match anything. A fresh
            // row starts without one (the operator picks it), so an unset
            // element is an incomplete row, caught here rather than saved
            // as a rule that silently matches nothing.
            if row.picker_element.trim().is_empty() {
                errors.push(DtFieldError {
                    scope: "row",
                    table_index: ti,
                    row_index: Some(ri),
                    cell_index: None,
                    field: "element",
                    item_index: None,
                    message: "row needs a data-source element".to_string(),
                });
            }

            let level_finding = match row.level {
                Some(n) if n < 1 => Some("level must be 1 or more"),
                None if some_row_has_level => Some("every row needs a level when one row has one"),
                _ => None,
            };
            if let Some(message) = level_finding {
                errors.push(DtFieldError {
                    scope: "row",
                    table_index: ti,
                    row_index: Some(ri),
                    cell_index: None,
                    field: "level",
                    item_index: None,
                    message: message.to_string(),
                });
            }

            for message in style_json_findings_of(row.style_json.as_deref()) {
                errors.push(DtFieldError {
                    scope: "row",
                    table_index: ti,
                    row_index: Some(ri),
                    cell_index: None,
                    field: "style",
                    item_index: None,
                    message,
                });
            }
            for e in dt_condition::validate(&row.condition, ExprContext::Row) {
                errors.push(DtFieldError {
                    scope: "row",
                    table_index: ti,
                    row_index: Some(ri),
                    cell_index: None,
                    field: "condition",
                    item_index: None,
                    message: e.message,
                });
            }
            if let Some(json) = row.filter_json.as_deref().filter(|j| !j.trim().is_empty()) {
                match dt_filter::parse_filter_json(json) {
                    Err(message) => errors.push(DtFieldError {
                        scope: "row",
                        table_index: ti,
                        row_index: Some(ri),
                        cell_index: None,
                        field: "filter",
                        item_index: None,
                        message,
                    }),
                    Ok(predicates) => {
                        for e in dt_filter::validate_filter(&predicates) {
                            errors.push(DtFieldError {
                                scope: "row",
                                table_index: ti,
                                row_index: Some(ri),
                                cell_index: None,
                                field: "filter",
                                item_index: Some(e.predicate_index),
                                message: e.message,
                            });
                        }
                    }
                }
            }

            for (ci, cell) in row.cells.iter().enumerate() {
                for message in style_json_findings_of(cell.style_json.as_deref()) {
                    errors.push(DtFieldError {
                        scope: "cell",
                        table_index: ti,
                        row_index: Some(ri),
                        cell_index: Some(ci),
                        field: "style",
                        item_index: None,
                        message,
                    });
                }
                for e in dt_condition::validate(&cell.condition, ExprContext::Cell) {
                    errors.push(DtFieldError {
                        scope: "cell",
                        table_index: ti,
                        row_index: Some(ri),
                        cell_index: Some(ci),
                        field: "condition",
                        item_index: None,
                        message: e.message,
                    });
                }
                if let Some(json) = cell.value_json.as_deref().filter(|j| !j.trim().is_empty()) {
                    match dt_value::parse_value_json(json) {
                        Err(message) => errors.push(DtFieldError {
                            scope: "cell",
                            table_index: ti,
                            row_index: Some(ri),
                            cell_index: Some(ci),
                            field: "value",
                            item_index: None,
                            message,
                        }),
                        Ok(parts) => {
                            for e in dt_value::validate_value(&parts) {
                                errors.push(DtFieldError {
                                    scope: "cell",
                                    table_index: ti,
                                    row_index: Some(ri),
                                    cell_index: Some(ci),
                                    field: "value",
                                    item_index: Some(e.part_index),
                                    message: e.message,
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    errors
}

/// Findings for an optional `style_json` blob; blank is "no style".
fn style_json_findings_of(style_json: Option<&str>) -> Vec<String> {
    style_json
        .filter(|json| !json.trim().is_empty())
        .map(css_writer::style_json_findings)
        .unwrap_or_default()
}

/// A separate type from [`DtFieldError`] rather than a reuse: the
/// addressing differs (there is one grid per view, so there is no
/// `table_index`), and a shared type would make the Bands surface read
/// its findings off a field named for tables.
#[derive(Debug, Clone, Serialize)]
pub struct DrivenFieldError {
    /// `grid` | `band` | `cell`.
    pub scope: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub band_index: Option<usize>,
    /// Absent on a band's *default* cell, which has no axis position.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell_index: Option<usize>,
    /// `condition` | `guard` | `name` | `value` | `style`.
    pub field: &'static str,
    /// Index within a list-valued field (a value part).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_index: Option<usize>,
    pub message: String,
}

/// Validate a submitted band set. Empty findings = it may be persisted.
///
/// The guard is checked in [`ExprContext::BandGuard`], which is the
/// point of this function: the printer evaluates a band guard with
/// `node: None`, so a `node.*` guard is silently false and the band
/// paints nothing at all. Rejecting it here turns a mystery at render
/// time into a marked field at save time.
///
/// Band **names are deliberately not required to be unique**, unlike
/// table names. A name is the `datei-driven-band-*` class the printer
/// stamps, and two bands sharing a name share one style rule — which is
/// how an operator styles "every header band" regardless of which
/// definition fired. Every name must satisfy the name rule.
pub fn driven_validate_bands(def: &DrivenGridDef) -> Vec<DrivenFieldError> {
    let mut errors = Vec::new();

    for (bi, band) in def.bands.iter().enumerate() {
        if let Some(message) = name_error("band", &band.name) {
            errors.push(DrivenFieldError {
                scope: "band",
                band_index: Some(bi),
                cell_index: None,
                field: "name",
                item_index: None,
                message,
            });
        }

        for e in dt_condition::validate(&band.guard, ExprContext::BandGuard) {
            errors.push(DrivenFieldError {
                scope: "band",
                band_index: Some(bi),
                cell_index: None,
                field: "guard",
                item_index: None,
                message: e.message,
            });
        }

        // The default cell carries no axis position: it is what every
        // column with no override paints, so its findings address the
        // band with `cell_index: None`.
        if let Some(cell) = band.default_cell.as_ref() {
            push_driven_cell_findings(&mut errors, bi, None, cell);
        }
        for (ci, cell) in band.cells.iter().enumerate() {
            push_driven_cell_findings(&mut errors, bi, Some(ci), cell);
        }
    }

    errors
}

/// Findings for one band cell — the band's default cell when
/// `cell_index` is `None`, otherwise the override at that axis position.
fn push_driven_cell_findings(
    errors: &mut Vec<DrivenFieldError>,
    band_index: usize,
    cell_index: Option<usize>,
    cell: &DtCellDef,
) {
    let scope = if cell_index.is_some() { "cell" } else { "band" };

    for e in dt_condition::validate(&cell.condition, ExprContext::BandCell) {
        errors.push(DrivenFieldError {
            scope,
            band_index: Some(band_index),
            cell_index,
            field: "condition",
            item_index: None,
            message: e.message,
        });
    }

    for message in style_json_findings_of(cell.style_json.as_deref()) {
        errors.push(DrivenFieldError {
            scope,
            band_index: Some(band_index),
            cell_index,
            field: "style",
            item_index: None,
            message,
        });
    }

    if let Some(json) = cell.value_json.as_deref().filter(|j| !j.trim().is_empty()) {
        match dt_value::parse_value_json(json) {
            Err(message) => errors.push(DrivenFieldError {
                scope,
                band_index: Some(band_index),
                cell_index,
                field: "value",
                item_index: None,
                message,
            }),
            Ok(parts) => {
                for e in dt_value::validate_value(&parts) {
                    errors.push(DrivenFieldError {
                        scope,
                        band_index: Some(band_index),
                        cell_index,
                        field: "value",
                        item_index: Some(e.part_index),
                        message: e.message,
                    });
                }
            }
        }
    }
}

/// Flatten findings into the one line a caller shows when it cannot
/// render them per-field.
///
/// The authoring surface marks each finding on its own input and needs
/// no summary; the CLI has one stream and a `Vec` to put in it. Both
/// say the same thing about the same document because both say this.
pub fn summarise(messages: impl IntoIterator<Item = String>) -> String {
    let messages: Vec<String> = messages.into_iter().collect();
    match messages.len() {
        0 => String::new(),
        1 => messages.into_iter().next().unwrap_or_default(),
        n => format!("{}  (and {} more problems)", messages[0], n - 1),
    }
}
