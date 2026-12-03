//! Reading a loaded TOC, and resolving its links against live views.
//!
//! Resolution is deliberately *not* cached into the declaration. A
//! driving-file reload deletes every `driven_window` row for a view and
//! rebuilds it, so a heading or position captured at load time would
//! silently disagree with the page the entry links to. What a link
//! stores is its target; everything else is read here, now.

use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension};

use super::error::IrError;
use super::toc::{EntryKind, Part, Target, TocRow};
use super::types::ViewId;
use super::view_config::{resolve_unit_model, UnitModel};

/// One entry of a TOC, resolved against the views as they stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedEntry {
    /// Nesting depth; 0 is a top-level entry.
    pub depth: i64,
    pub kind: ResolvedKind,
    /// The entries after it that are deeper than itself are laid out as
    /// a grid.
    pub grid: bool,
}

impl ResolvedEntry {
    /// The entry's links: a leaf's one, a line's in order, a branch's none.
    pub fn links(&self) -> impl Iterator<Item = &ResolvedLink> {
        let (leaf, parts) = match &self.kind {
            ResolvedKind::Leaf(link) => (Some(link), &[][..]),
            ResolvedKind::Line(parts) => (None, &parts[..]),
            ResolvedKind::Branch { .. } => (None, &[][..]),
        };
        leaf.into_iter().chain(parts.iter().filter_map(|p| match p {
            ResolvedPart::Link(link) => Some(link),
            ResolvedPart::Text(_) => None,
        }))
    }
}

/// What a resolved entry is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedKind {
    /// A heading over the entries after it that are deeper than itself.
    Branch {
        heading: String,
    },
    Leaf(ResolvedLink),
    /// Text and links on one line, in order.
    Line(Vec<ResolvedPart>),
}

/// One part of a resolved line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedPart {
    Text(String),
    Link(ResolvedLink),
}

/// A link resolved against the views as they stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLink {
    /// The view the link routes to; `None` when it names none.
    pub view_name: Option<String>,
    /// What in the view it routes to.
    pub target: LinkTarget,
    /// The link's own label, else its target's label as the view
    /// currently holds it.
    pub label: String,
    /// Why the link does not route. `None` when it resolves.
    pub unresolved: Option<Unresolved>,
}

impl ResolvedLink {
    /// Whether this link routes a reader somewhere.
    pub fn is_link(&self) -> bool {
        self.view_name.is_some() && self.unresolved.is_none()
    }
}

/// What in its view a link routes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// The view itself: its first unit.
    View,
    /// A window of a driven view (`?w=`).
    Window(String),
    /// The unit holding a node, by its durable id (`?at=`).
    Node(String),
}

/// Why a link could not be resolved. Its own closed vocabulary,
/// separate from the loader's: a skip says the *declaration* was
/// unusable, an unresolved says the declaration was fine and the
/// *target* is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unresolved {
    /// The link names no view, and none could be inferred.
    NoView,
    /// The project has no view of that name.
    NoSuchView,
    /// The view does not declare a window of that id.
    NoSuchWindow,
    /// No unit of the view holds a node of that durable id.
    NoSuchNode,
}

impl Unresolved {
    pub fn as_str(self) -> &'static str {
        match self {
            Unresolved::NoView => "no view named",
            Unresolved::NoSuchView => "no such view",
            Unresolved::NoSuchWindow => "no such window",
            Unresolved::NoSuchNode => "no such node",
        }
    }
}

/// A TOC's entries in declaration order, as stored.
pub fn read_toc(conn: &Connection, toc_id: i64) -> Result<Vec<TocRow>, IrError> {
    let mut parts: HashMap<i64, Vec<Part>> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT entry_idx, text, view_name, fragment, label FROM toc_part \
         WHERE toc_id = ?1 ORDER BY entry_idx, part_idx",
    )?;
    let rows = stmt.query_map(params![toc_id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    })?;
    for row in rows {
        let (entry_idx, text, view_name, fragment, label) = row?;
        parts.entry(entry_idx).or_default().push(match text {
            Some(text) => Part::Text(text),
            None => Part::Link { target: Target { view_name, fragment }, label },
        });
    }

    let mut stmt = conn.prepare(
        "SELECT entry_idx, depth, kind, label, view_name, fragment, grid FROM toc_entry \
         WHERE toc_id = ?1 ORDER BY entry_idx",
    )?;
    let rows = stmt.query_map(params![toc_id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, bool>(6)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (entry_idx, depth, kind, label, view_name, fragment, grid) = row?;
        let kind = match kind.as_str() {
            "branch" => EntryKind::Branch,
            "leaf" => EntryKind::Leaf(Target { view_name, fragment }),
            _ => EntryKind::Line(parts.remove(&entry_idx).unwrap_or_default()),
        };
        out.push(TocRow { depth, label, kind, grid });
    }
    Ok(out)
}

/// What resolution needs of a view, read once per view a TOC names.
struct ViewInfo {
    id: ViewId,
    label: String,
    /// Its windows by id, with their labels, when the view is driven;
    /// `None` when its units are reached through nodes.
    windows: Option<HashMap<String, String>>,
}

/// A TOC's entries resolved against the views as they stand.
///
/// One read per distinct view the TOC names, not one per link: on the
/// bibles corpus that is 1 read rather than 930.
pub fn resolve_toc(conn: &Connection, toc_id: i64) -> Result<Vec<ResolvedEntry>, IrError> {
    let rows = read_toc(conn, toc_id)?;
    let mut views: HashMap<String, Option<ViewInfo>> = HashMap::new();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let kind = match row.kind {
            EntryKind::Branch => ResolvedKind::Branch { heading: row.label.unwrap_or_default() },
            EntryKind::Leaf(target) => ResolvedKind::Leaf(resolve_link(conn, &mut views, target, row.label)?),
            EntryKind::Line(parts) => {
                let mut resolved = Vec::with_capacity(parts.len());
                for part in parts {
                    resolved.push(match part {
                        Part::Text(text) => ResolvedPart::Text(text),
                        Part::Link { target, label } => {
                            ResolvedPart::Link(resolve_link(conn, &mut views, target, label)?)
                        }
                    });
                }
                ResolvedKind::Line(resolved)
            }
        };
        out.push(ResolvedEntry { depth: row.depth, kind, grid: row.grid });
    }
    Ok(out)
}

/// One link resolved. The fragment means what the view's units are
/// addressed by: a window in a driven view, a node in any other.
fn resolve_link(
    conn: &Connection,
    views: &mut HashMap<String, Option<ViewInfo>>,
    target: Target,
    label: Option<String>,
) -> Result<ResolvedLink, IrError> {
    let Target { view_name, fragment } = target;
    let Some(view_name) = view_name else {
        let fragment = fragment.unwrap_or_default();
        return Ok(ResolvedLink {
            view_name: None,
            label: label.unwrap_or_else(|| fragment.clone()),
            target: LinkTarget::Window(fragment),
            unresolved: Some(Unresolved::NoView),
        });
    };
    if !views.contains_key(&view_name) {
        let info = view_info(conn, &view_name)?;
        views.insert(view_name.clone(), info);
    }
    let Some(view) = views.get(&view_name).and_then(|v| v.as_ref()) else {
        return Ok(ResolvedLink {
            label: label.unwrap_or_else(|| view_name.clone()),
            view_name: Some(view_name),
            target: match fragment {
                Some(fragment) => LinkTarget::Node(fragment),
                None => LinkTarget::View,
            },
            unresolved: Some(Unresolved::NoSuchView),
        });
    };
    let (target, own, unresolved) = match (fragment, &view.windows) {
        (None, _) => {
            let own = if view.label.is_empty() {
                view_name.clone()
            } else {
                view.label.clone()
            };
            (LinkTarget::View, own, None)
        }
        (Some(window), Some(windows)) => match windows.get(&window) {
            Some(own) => (LinkTarget::Window(window), own.clone(), None),
            None => (LinkTarget::Window(window.clone()), window, Some(Unresolved::NoSuchWindow)),
        },
        // A node has no label of its own: the entry shows its id.
        (Some(id), None) => {
            let found = super::cross_view::find_chunk_for_durable_id(conn, view.id, &id)?.is_some();
            (LinkTarget::Node(id.clone()), id, (!found).then_some(Unresolved::NoSuchNode))
        }
    };
    Ok(ResolvedLink {
        view_name: Some(view_name),
        target,
        label: label.unwrap_or(own),
        unresolved,
    })
}

/// What resolution needs of the named view; `None` when the project has
/// no such view.
///
/// A driven view's windows are read in one pass, by id, with their
/// labels, a window without a label showing its id.
fn view_info(conn: &Connection, view_name: &str) -> Result<Option<ViewInfo>, IrError> {
    let Some((id, label)) = conn
        .query_row("SELECT id, label FROM views WHERE name = ?1", params![view_name], |r| {
            Ok((ViewId(r.get(0)?), r.get::<_, String>(1)?))
        })
        .optional()?
    else {
        return Ok(None);
    };
    let windows = match resolve_unit_model(conn, id)? {
        UnitModel::DrivenWindows => {
            let mut stmt = conn.prepare("SELECT window_id, label FROM driven_window WHERE view_id = ?1")?;
            let rows =
                stmt.query_map(params![id.0], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
            let mut windows = HashMap::new();
            for row in rows {
                let (window_id, label) = row?;
                let label = label.unwrap_or_else(|| window_id.clone());
                windows.insert(window_id, label);
            }
            Some(windows)
        }
        UnitModel::Chunks | UnitModel::Whole => None,
    };
    Ok(Some(ViewInfo { id, label, windows }))
}
