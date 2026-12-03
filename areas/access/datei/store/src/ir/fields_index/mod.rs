//! The project's field values: the `field_*` tables.
//!
//! The sole writer of those tables. It reads the IR and writes no loaded
//! or configuration table. The value rules for dates and numbers are
//! described in `docs/architecture/fields.md`.
//!
//! - `values` — pure parsing of date and number values.
//! - `units` — a view's units, their ranges and each file's `teiHeader`.
//! - `extract` — the values of every field in every unit of a view, and the values left out because
//!   they do not parse.
//! - `read` — a view's units, values and narrow field definitions, as the finder reads them.
//! - `build` — the build of the tables, in one transaction.
//! - `fingerprint` — the hash of every input the values are built from.
//! - `status` — whether the values are missing, current or out of date.

pub use datei_core::ir::fields_index::*;

pub mod build;
pub mod extract;
pub mod fingerprint;
pub mod read;
pub mod status;
pub mod units;

pub use build::BuildReport;
pub use extract::Problem;
pub use fingerprint::{fingerprint, Fingerprint, Part};
pub use read::{finder_fields, read_view, FieldRow, FinderField, UnitRows, ViewRows};
use rusqlite::Connection;
pub use status::{ensure_publishable, status, BuiltFields, Cause, FieldsStatus};
pub use values::{parse_date, year_of_day};

use super::error::IrError;
use super::fields::FieldDef;
use super::types::ViewId;
use super::view_config;

/// The version of the value rules and of the placement of elements into
/// units; part of the fingerprint. Bump it when the reading of dates,
/// numbers or text, the collapsing of whitespace or the membership of
/// elements in units changes.
pub const ENGINE_VERSION: u32 = 1;

/// A view with fields. The build and the fingerprint both list views
/// through [`field_views`], so they cannot disagree on which views the
/// tables hold.
pub struct FieldView {
    pub id: ViewId,
    pub name: String,
    pub fields: Vec<FieldDef>,
}

/// Every view with at least one field, by id.
pub fn field_views(conn: &Connection) -> Result<Vec<FieldView>, IrError> {
    let named: Vec<(ViewId, String)> = conn
        .prepare("SELECT id, name FROM views ORDER BY id")?
        .query_map([], |r| Ok((ViewId(r.get(0)?), r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut views = Vec::new();
    for (id, name) in named {
        let fields = view_config::resolve_finder_fields(conn, id)?;
        if !fields.is_empty() {
            views.push(FieldView { id, name, fields });
        }
    }
    Ok(views)
}
