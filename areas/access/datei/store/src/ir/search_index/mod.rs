//! The project's search index: the `search_*` tables.
//!
//! The sole writer of those tables. It reads the IR and the search-string
//! engine ([`super::search_strings`]) and writes no loaded or
//! configuration table. The tables and the fingerprint are described in
//! `docs/architecture/search-index.md`.
//!
//! - `build` — the build of the index, in one transaction.
//! - `fingerprint` — the hash of every input the index is built from.
//! - `status` — whether the index is missing, current or out of date.

pub mod build;
pub mod fingerprint;
pub mod status;

use std::collections::HashMap;

pub use build::{BuildProgress, BuildReport, Diagnostic, StoredDiagnostic};
pub use fingerprint::{fingerprint, Fingerprint, Part};
use rusqlite::Connection;
pub use status::{
    ensure_publishable, free_text_problems, in_savepoint, status, write_paths, BuiltIndex, Cause, IndexStatus,
    StatusReport, FILES_NAMED,
};

use super::error::IrError;
use super::types::{SourceFileId, ViewId};
use super::view_config::{self, UnitModel};
use super::view_files::{self, ViewFileKind};

/// The version of the tokenization and the index layout; part of the
/// fingerprint. Bump it when the tokenization, the placement of nodes into
/// units, the index layout or a Unicode dependency changes.
pub const ENGINE_VERSION: u32 = 8;

/// A case form as `search_case_fts` holds it: each ASCII capital `A`–`Z`
/// as its tag character U+E0041–U+E005A, every other character as given.
/// Tokenization strips format characters, and the profile refuses the tag
/// capitals as word characters ([`is_tag_capital`]), so no form holds one
/// of its own. A change here changes the index: bump [`ENGINE_VERSION`].
pub fn case_term(case_form: &str) -> String {
    case_form
        .chars()
        .map(|c| match c {
            'A'..='Z' => char::from_u32(TAG_OFFSET + u32::from(c)).expect("a tag character"),
            c => c,
        })
        .collect()
}

/// `c` is a tag capital, the character [`case_term`] writes for an ASCII
/// capital.
pub fn is_tag_capital(c: char) -> bool {
    u32::from(c)
        .checked_sub(TAG_OFFSET)
        .and_then(char::from_u32)
        .is_some_and(|ascii| ascii.is_ascii_uppercase())
}

/// The distance from an ASCII character to its Unicode tag character.
pub const TAG_OFFSET: u32 = 0xE0000;

/// The window sets of the `file_driven` view `view`: each set id with the
/// declared `window_id`s of its windows.
pub fn window_sets(conn: &Connection, view: ViewId) -> Result<HashMap<i64, Vec<String>>, IrError> {
    let mut out: HashMap<i64, Vec<String>> = HashMap::new();
    let mut stmt = conn.prepare_cached("SELECT set_id, window_id FROM search_window_sets WHERE view_id = ?1")?;
    let mut rows = stmt.query([view.0])?;
    while let Some(r) = rows.next()? {
        out.entry(r.get(0)?).or_default().push(r.get(1)?);
    }
    Ok(out)
}

/// A view as the index treats it. The build and the fingerprint both list
/// views through [`views`], so they cannot disagree on which views the
/// index holds.
pub struct IndexView {
    pub id: ViewId,
    pub name: String,
    /// The view's units; `None` for a view that sets `search.exclude`.
    pub searched: Option<UnitModel>,
}

/// Whether any view is searched, i.e. sets no `search.exclude`.
pub fn has_searched_view(conn: &Connection) -> Result<bool, IrError> {
    Ok(views(conn)?.iter().any(|v| v.searched.is_some()))
}

/// Every view, by id.
pub fn views(conn: &Connection) -> Result<Vec<IndexView>, IrError> {
    let named: Vec<(ViewId, String)> = conn
        .prepare("SELECT id, name FROM views ORDER BY id")?
        .query_map([], |r| Ok((ViewId(r.get(0)?), r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    named
        .into_iter()
        .map(|(id, name)| {
            let searched = if view_config::resolve_search_excluded(conn, id)? {
                None
            } else {
                Some(view_config::resolve_unit_model(conn, id)?)
            };
            Ok(IndexView { id, name, searched })
        })
        .collect()
}

/// The TEI files bound to `view`, in bind order.
pub fn tei_files(conn: &Connection, view: ViewId) -> Result<Vec<SourceFileId>, IrError> {
    Ok(view_files::list_bindings(conn, view)?
        .into_iter()
        .filter(|b| b.kind == ViewFileKind::Tei)
        .map(|b| b.source_file_id)
        .collect())
}
