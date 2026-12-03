//! The edition header's links — a project's ordered list of the views,
//! index pages and the search its header links (`[[project.header]]`,
//! stored as `project_meta.header_json`). An empty list leaves the header
//! to the presenter's default. See `docs/architecture/viewer.md`.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::error::IrError;
use super::indexes::Index;

/// One header entry: exactly one target, and the text it shows instead
/// of the target's own name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeaderEntry {
    /// The name of a published view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// The slug of a declared index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    /// `true` names the search.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub search: bool,
    /// Shown instead of the target's own name; not blank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// What a header entry links.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HeaderTarget {
    View(String),
    Index(String),
    Search,
}

impl HeaderEntry {
    /// The entry's one target; `None` when it names none or more than one.
    pub fn target(&self) -> Option<HeaderTarget> {
        match (&self.view, &self.index, self.search) {
            (Some(view), None, false) => Some(HeaderTarget::View(view.clone())),
            (None, Some(index), false) => Some(HeaderTarget::Index(index.clone())),
            (None, None, true) => Some(HeaderTarget::Search),
            _ => None,
        }
    }
}

impl std::fmt::Display for HeaderTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HeaderTarget::View(name) => write!(f, "view {name:?}"),
            HeaderTarget::Index(slug) => write!(f, "index {slug:?}"),
            HeaderTarget::Search => f.write_str("search"),
        }
    }
}

/// Refuse a list the header cannot show: an entry naming no target or
/// more than one, a view not among `views` (each with whether it is
/// published) or not published, an index that is not declared, a blank
/// label, or a target an earlier entry names. An entry is named by its
/// position, from 1, and its target.
pub fn validate(entries: &[HeaderEntry], views: &[(&str, bool)], indexes: &[Index]) -> Result<(), IrError> {
    let mut seen = HashSet::new();
    for (i, entry) in entries.iter().enumerate() {
        let n = i + 1;
        let Some(target) = entry.target() else {
            return Err(IrError::InvalidConfig(format!(
                "header entry {n}: names no target or more than one; give exactly one of \
                 view, index or search = true"
            )));
        };
        let refuse = |problem: &str| IrError::InvalidConfig(format!("header entry {n}: {target}: {problem}"));
        match &target {
            HeaderTarget::View(name) => match views.iter().find(|(v, _)| v == name) {
                None => return Err(refuse("the project has no such view")),
                Some((_, false)) => return Err(refuse("the view is not published")),
                Some((_, true)) => {}
            },
            HeaderTarget::Index(slug) if !indexes.iter().any(|x| &x.slug == slug) => {
                return Err(refuse("the project declares no such index"));
            }
            _ => {}
        }
        if entry.label.as_deref().is_some_and(|l| l.trim().is_empty()) {
            return Err(refuse("the label is blank"));
        }
        if !seen.insert(target.clone()) {
            return Err(refuse("an earlier entry names the same target"));
        }
    }
    Ok(())
}

/// The project's header list; empty when no row is stored.
pub fn read(conn: &Connection) -> Result<Vec<HeaderEntry>, IrError> {
    let row: Option<String> = conn
        .query_row("SELECT value FROM project_meta WHERE key = 'header_json'", [], |r| r.get(0))
        .optional()?;
    Ok(match row {
        Some(json) => serde_json::from_str(&json)?,
        None => Vec::new(),
    })
}
