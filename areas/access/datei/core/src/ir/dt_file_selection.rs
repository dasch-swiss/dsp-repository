//! A DaTEI Table's data-source file set — an explicit tri-state.
//!
//! A table renders against some set of the view's bound TEI files. That
//! set is one of three things, and they are genuinely distinct:
//!
//! - **All** — every TEI file the view *currently* binds. This tracks bindings: a file bound after
//!   the table was configured is included. It is therefore a sentinel, NOT a snapshot of "every id
//!   that exists now" (a snapshot would stop tracking).
//! - **None** — no files. The table matches nothing. This is the default a fresh table carries, so
//!   an operator picks a source rather than a corpus-scale "all" being assumed (see
//!   `docs/architecture/corpus-shape.md`).
//! - **Ids** — an explicit subset of `source_file_id`s.
//!
//! # Storage
//!
//! Persisted in `dt_tables.file_ids_json` (`TEXT NULL`) as a small **tagged**
//! JSON string — not a bare array, so `All` and a subset that happens to
//! list every file stay distinguishable:
//!
//! - SQL `NULL` / absent → `None`
//! - `{"kind":"all"}` → `All`
//! - `{"kind":"ids","ids":[1,2,3]}` → `Ids`
//!
//! Config-document (backup/restore) uses a *different* representation
//! keyed on `original_path` (see `config_doc`), so this type is converted
//! explicitly at each boundary rather than deriving `Serialize` onto the
//! column.

use super::types::SourceFileId;

/// A table's data-source file set. See the module docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DtFileSelection {
    /// No files — the table matches nothing (the new-table default).
    None,
    /// Every TEI file the view currently binds (tracks bindings).
    All,
    /// An explicit subset of source files.
    Ids(Vec<SourceFileId>),
}

impl DtFileSelection {
    /// Parse a `dt_tables.file_ids_json` value. Absent, empty, or an
    /// unrecognised/invalid blob reads as [`None`](DtFileSelection::None) —
    /// the safe default, never "all".
    pub fn from_json(json: Option<&str>) -> Self {
        let Some(raw) = json else {
            return DtFileSelection::None;
        };
        let raw = raw.trim();
        if raw.is_empty() {
            return DtFileSelection::None;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
            return DtFileSelection::None;
        };
        match value.get("kind").and_then(|k| k.as_str()) {
            Some("all") => DtFileSelection::All,
            Some("ids") => {
                let ids = value
                    .get("ids")
                    .and_then(|v| v.as_array())
                    .map(|arr| arr.iter().filter_map(|v| v.as_i64()).map(SourceFileId).collect::<Vec<_>>())
                    .unwrap_or_default();
                DtFileSelection::Ids(ids)
            }
            _ => DtFileSelection::None,
        }
    }

    /// Serialise to the `dt_tables.file_ids_json` value. `None` stores as
    /// SQL `NULL`.
    pub fn to_json(&self) -> Option<String> {
        match self {
            DtFileSelection::None => Option::None,
            DtFileSelection::All => Some(r#"{"kind":"all"}"#.to_string()),
            DtFileSelection::Ids(ids) => {
                let ids: Vec<i64> = ids.iter().map(|s| s.0).collect();
                Some(serde_json::json!({ "kind": "ids", "ids": ids }).to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_and_empty_and_garbage_are_none() {
        assert_eq!(DtFileSelection::from_json(None), DtFileSelection::None);
        assert_eq!(DtFileSelection::from_json(Some("")), DtFileSelection::None);
        assert_eq!(DtFileSelection::from_json(Some("  ")), DtFileSelection::None);
        assert_eq!(DtFileSelection::from_json(Some("not json")), DtFileSelection::None);
        // An untagged bare array (the OLD encoding) is no longer "all" — it
        // reads as None, the safe default. Break-and-reconfigure per policy.
        assert_eq!(DtFileSelection::from_json(Some("[1,2]")), DtFileSelection::None);
        assert_eq!(DtFileSelection::from_json(Some(r#"{"kind":"other"}"#)), DtFileSelection::None);
    }

    #[test]
    fn all_round_trips() {
        assert_eq!(DtFileSelection::from_json(Some(r#"{"kind":"all"}"#)), DtFileSelection::All);
        assert_eq!(DtFileSelection::All.to_json().as_deref(), Some(r#"{"kind":"all"}"#));
        // Round-trip through storage.
        assert_eq!(
            DtFileSelection::from_json(DtFileSelection::All.to_json().as_deref()),
            DtFileSelection::All
        );
    }

    #[test]
    fn ids_round_trip() {
        let sel = DtFileSelection::Ids(vec![SourceFileId(3), SourceFileId(1)]);
        let json = sel.to_json();
        assert_eq!(DtFileSelection::from_json(json.as_deref()), sel);
    }

    #[test]
    fn none_stores_as_null() {
        assert_eq!(DtFileSelection::None.to_json(), None);
    }
}
