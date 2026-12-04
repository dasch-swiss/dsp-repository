//! Table-of-contents loader — a declared navigation tree over units.
//!
//! A TOC is a TEI artefact that states which units to offer a reader,
//! in what nesting, under what headings. A project generates it with
//! its own script and loads it; DaTEI stores what it declares and
//! never derives it. Like a driving file it is a *loaded artefact*
//! (the Configurator's `state-model.md`, dsp-incubator): not the loaded state, not
//! configuration, not derived.
//!
//! Format:
//!
//! ```xml
//! <standOff>
//!   <list type="toc">
//!     <item>
//!       <list rend="grid">
//!         <head>Génesis</head>
//!         <item corresp="bibles#GEN.1">1</item>
//!         <item corresp="bibles#GEN.2">2</item>
//!       </list>
//!     </item>
//!   </list>
//! </standOff>
//! ```
//!
//! An `<item>` is a **leaf** when it carries `@corresp`, its target: a
//! view (`werk`), or a view and a fragment (`bibles#GEN.1`) — a window
//! of a driven view, a node's durable id in any other view. Its text,
//! when it has any, is its label in the TOC; without text the TOC shows
//! the target's own label. It is a **line** when it holds `<ref target>`
//! links: its text and links, in order, on one line. It is a **branch**
//! when it holds a `<list>`: that list's `<head>`, else the item's own
//! text, is the branch's heading, the list's `<item>`s are the branch's
//! children, and `grid` among the list's `@rend` words lays them out as
//! a grid. A branch names no unit.
//!
//! Labels and headings are plain text. An element inside one, other
//! than a line's `<ref>`, is reported, never interpreted.
//!
//! A TOC is loaded with a [`TocRole`]: the project's landing TOC, or a
//! panel beside the views it names.
//!
//! Nesting is TEI's own, `<item>` → `<list>` → `<item>`, to any depth.
//! [`load`] searches the whole document for the outermost
//! `<list type="toc">`s.
//!
//! Parsed with **roxmltree** for the same reason
//! [`super::driving_file`] uses it: the file is small and loading it
//! needs random access rather than streaming.
//!
//! This module writes `toc`, `toc_entry`, `toc_part` and `toc_skip` and
//! nothing else writes them. It resolves nothing — a leaf's target is looked
//! up against the live views at read time
//! ([`super::toc_read::resolve_toc`]), never captured here, because a
//! driving-file reload replaces every `driven_window` row and a
//! captured position or heading would then be wrong.

use roxmltree::Node;
use rusqlite::{params, Connection, OptionalExtension};

use super::error::IrError;

/// What one [`load`] call wrote, plus what it could not store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadReport {
    /// The TOC's row id.
    pub toc_id: i64,
    /// Entries stored — branches, leaves and lines together.
    pub entries: usize,
    /// Leaf entries.
    pub leaves: usize,
    /// Declared constructs this load could not store.
    pub skipped: Vec<SkippedEntry>,
}

/// One construct a [`load`] could not store, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedEntry {
    /// The element's qualified name as the file spells it.
    pub element: String,
    /// Why it could not be stored.
    pub reason: SkipReason,
}

/// Why a construct was skipped. A closed set: the operator report
/// groups by it, so a free-text reason would break grouping.
///
/// Deliberately its own vocabulary rather than
/// [`super::driving_file::SkipReason`]. That one's labels name
/// `<link>`, `<ptr>` and `<linkGrp>` — constructs a TOC does not have —
/// and its `from_str` lists every variant exhaustively, so a TOC-only
/// variant there would be a row its reader can never produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// Neither a target, a list nor a link: the item declares nothing
    /// to navigate to and nothing to group, so there is no entry to
    /// make. Also an empty `@corresp`, and a `<ref>` without a target.
    Empty,
    /// A list child this loader does not read. A TOC is built from
    /// `<item>`s, and a nested list's `<head>` heads its branch.
    UnexpectedChild,
    /// The `<head>` of a list under a linked entry: the entry's own link
    /// is its heading, so the head is not read.
    HeadUnderLink,
    /// A branch whose list has no `<head>` and whose item no text: a
    /// group without a heading, so it and its list are not stored.
    NoHeading,
    /// An element inside a label or a heading. The element is not read;
    /// the text around it is.
    MarkupInLabel,
}

impl SkipReason {
    pub fn as_str(self) -> &'static str {
        match self {
            SkipReason::Empty => "neither a target nor a list",
            SkipReason::UnexpectedChild => "not an <item>",
            SkipReason::HeadUnderLink => "a heading under a link",
            SkipReason::NoHeading => "a list without a heading",
            SkipReason::MarkupInLabel => "an element in a label",
        }
    }

    /// The inverse of [`as_str`](Self::as_str), for reading a stored
    /// skip back.
    ///
    /// Every variant is listed, so adding one without giving it a label
    /// here is a compile error rather than a row that silently reads
    /// back as a different reason.
    fn from_str(s: &str) -> Option<Self> {
        [
            SkipReason::Empty,
            SkipReason::UnexpectedChild,
            SkipReason::HeadUnderLink,
            SkipReason::NoHeading,
            SkipReason::MarkupInLabel,
        ]
        .into_iter()
        .find(|reason| reason.as_str() == s)
    }
}

/// Where a TOC shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TocRole {
    /// On the project's landing page. A project holds at most one.
    Landing,
    /// Beside the views its entries name.
    Panel,
}

impl TocRole {
    pub fn as_str(self) -> &'static str {
        match self {
            TocRole::Landing => "landing",
            TocRole::Panel => "panel",
        }
    }
}

/// What a leaf or a line's link points at: a view and, after the `#`,
/// a fragment — a window of a driven view, a node's durable id in any
/// other view. Which of the two is the view's to decide, at read time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// `None` when the value names no view (`#GEN.1`).
    pub view_name: Option<String>,
    /// `None` when the value names the view itself.
    pub fragment: Option<String>,
}

/// One part of a line, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Text(String),
    /// A `<ref>`: its target, and its text when it has any.
    Link {
        target: Target,
        label: Option<String>,
    },
}

/// What an entry is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    /// A heading over the entries after it that are deeper than itself.
    Branch,
    /// One link: an `<item>` with `@corresp`.
    Leaf(Target),
    /// Text and links on one line: an `<item>` holding `<ref>`s.
    Line(Vec<Part>),
}

/// One row of a loaded TOC, in declaration order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocRow {
    /// Nesting depth; 0 is a top-level entry.
    pub depth: i64,
    /// A branch's heading, or a leaf's own label. `None` on a leaf
    /// without text and on a line.
    pub label: Option<String>,
    pub kind: EntryKind,
    /// The entries after it that are deeper than itself are laid out as a
    /// grid (`rend="grid"` on its list).
    pub grid: bool,
}

/// What owns a list being walked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListOf {
    /// A `<list type="toc">` itself: its `<head>` heads nothing.
    Toc,
    /// A branch, which reads the list's `<head>` as its heading.
    Branch,
    /// A linked entry (a leaf or a line), whose own link is its heading.
    Entry,
}

pub fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn skip(skipped: &mut Vec<SkippedEntry>, node: Node<'_, '_>, reason: SkipReason) {
    skipped.push(SkippedEntry { element: qualified_name(node), reason });
}

/// A `@corresp` or `@target` as a [`Target`], trimmed; `None` when
/// empty.
///
/// `bibles#GEN.1` names a view and a fragment; `bibles` and `bibles#`
/// name the view itself; `#GEN.1` names a fragment and no view. The `#`
/// is the URI fragment separator and never part of the id.
pub fn parse_target(value: &str) -> Option<Target> {
    let value = value.trim();
    let non_empty = |s: &str| (!s.is_empty()).then(|| s.to_string());
    let (view, fragment) = match value.split_once('#') {
        Some((view, fragment)) => (non_empty(view), non_empty(fragment)),
        None => (non_empty(value), None),
    };
    (view.is_some() || fragment.is_some()).then_some(Target { view_name: view, fragment })
}

/// The element's name as the file spells it, prefix included.
fn qualified_name(node: Node<'_, '_>) -> String {
    match node
        .tag_name()
        .namespace()
        .and_then(|ns| node.lookup_prefix(ns).filter(|p| !p.is_empty()).map(str::to_string))
    {
        Some(prefix) => format!("{prefix}:{}", node.tag_name().name()),
        None => node.tag_name().name().to_string(),
    }
}

/// Every TOC in the project, by name.
pub fn list_tocs(conn: &Connection) -> Result<Vec<(i64, String)>, IrError> {
    let mut stmt = conn.prepare("SELECT id, name FROM toc ORDER BY name")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// The project's landing TOC, if it has one.
pub fn landing_toc(conn: &Connection) -> Result<Option<i64>, IrError> {
    Ok(conn
        .query_row("SELECT id FROM toc WHERE role = 'landing'", [], |r| r.get(0))
        .optional()?)
}

/// The panel TOC shown beside `view_name`: the first, by name, with a
/// leaf or a line's link naming it.
pub fn panel_toc_for_view(conn: &Connection, view_name: &str) -> Result<Option<(i64, String)>, IrError> {
    Ok(conn
        .query_row(
            "SELECT t.id, t.name FROM toc t WHERE t.role = 'panel' AND ( \
                EXISTS (SELECT 1 FROM toc_entry e WHERE e.toc_id = t.id AND e.view_name = ?1) \
                OR EXISTS (SELECT 1 FROM toc_part p WHERE p.toc_id = t.id AND p.view_name = ?1)) \
             ORDER BY t.name LIMIT 1",
            params![view_name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// What the last load of `toc_id` could not store.
pub fn get_skips(conn: &Connection, toc_id: i64) -> Result<Vec<SkippedEntry>, IrError> {
    let mut stmt = conn.prepare("SELECT element, reason FROM toc_skip WHERE toc_id = ?1 ORDER BY skip_idx")?;
    let rows = stmt.query_map(params![toc_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (element, reason) = row?;
        // A reason no variant claims is only reachable from a row
        // written by another build, which a schema bump rules out.
        if let Some(reason) = SkipReason::from_str(&reason) {
            out.push(SkippedEntry { element, reason });
        }
    }
    Ok(out)
}
