//! Typed accessor over the `view_files` join table.
//!
//! # Wire format
//!
//! `view_files` is a join table between `views` and `source_files`,
//! keyed by `(view_id, source_file_id, kind)`. `kind` is one of
//! `'tei' | 'odd' | 'css'` (CHECK-constrained at the SQL layer);
//! `sort_index` controls the ordering of files of the same `kind`
//! within a single view (used by the `ViewSpec` materializer to
//! preserve operator-specified order).
//!
//! Foreign-key policy:
//!
//! - `view_id → views.id` is `ON DELETE CASCADE`. Bindings are owned by the view; deleting the view
//!   removes the bindings.
//! - `source_file_id → source_files.id` is `ON DELETE RESTRICT`. A bound source file cannot be
//!   removed out from under a live view — the file-delete handler must `unbind_file` (or
//!   [`assert_unbound`]) first.
//!
//! See `src/ir/schema.rs` for the DDL.

use super::error::CoreError;
use super::types::{SourceFileId, ViewId};

/// Discriminator for the `view_files.kind` column.
///
/// The SQL `CHECK (kind IN ('tei','odd','css'))` constraint mirrors
/// this enum exactly; round-trip is via [`ViewFileKind::as_sql`] and
/// [`ViewFileKind::from_sql`]. Unknown strings on read surface as
/// [`CoreError::InvalidConfig`] — this should never fire in practice
/// because the CHECK constraint rejects bad writes at the SQL layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewFileKind {
    /// TEI source XML.
    Tei,
    /// ODD schema overlay (XML).
    Odd,
    /// CSS stylesheet bound to this view.
    Css,
}

impl ViewFileKind {
    /// Wire value used in the `kind` column.
    pub fn as_sql(&self) -> &'static str {
        match self {
            ViewFileKind::Tei => "tei",
            ViewFileKind::Odd => "odd",
            ViewFileKind::Css => "css",
        }
    }

    /// Parse the wire value back into a typed enum. Returns
    /// `CoreError::InvalidConfig` on unknown input (should never
    /// happen given the SQL CHECK constraint).
    pub fn from_sql(s: &str) -> Result<Self, CoreError> {
        match s {
            "tei" => Ok(ViewFileKind::Tei),
            "odd" => Ok(ViewFileKind::Odd),
            "css" => Ok(ViewFileKind::Css),
            other => Err(CoreError::InvalidConfig(format!("unknown view_files.kind: {other:?}"))),
        }
    }
}

/// One row from `view_files`, scoped to a single view.
///
/// The `view_id` is not carried on the struct because callers
/// always have it in context (it is the key to [`list_bindings`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewFileBinding {
    pub source_file_id: SourceFileId,
    pub kind: ViewFileKind,
    pub sort_index: i32,
}

/// A view binding a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundView {
    pub view_id: ViewId,
    pub slug: String,
    pub label: String,
}
