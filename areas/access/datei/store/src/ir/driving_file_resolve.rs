//! Second-pass pointer resolution for a loaded driving file.
//!
//! [`crate::ir::driving_file::load`] writes every `driven_cell.pointer_text`
//! verbatim, leaving `node_id` and `unresolved_reason` both NULL. This
//! module is the separate pass that fills them in, mirroring the shape
//! of [`crate::ir::resolve`] (which drains `pending_pointers` into
//! `ref_edges`) — but a driving file's pointers are **not** the
//! corpus's own reference graph: they are never written to
//! `pending_pointers` or `ref_edges`, which are wiped and rebuilt
//! whenever the pointer-config changes. `driven_cell` is a separate,
//! parallel store precisely so a pointer-config change cannot destroy
//! an operator's alignment assertions.
//!
//! # Pointer forms
//!
//! `pointer_text` is one of:
//!
//! 1. `path#xml_id` — a TEI relative reference, e.g. `1553.xml#GEN.1.1`. Resolved as a two-key
//!    lookup: `source_files.original_path` = `path`, then `nodes.xml_id = xml_id` within that file.
//! 2. `path#xpath(//elem[N])` — TEI's `xpath()` pointer scheme, percent-encoded (e.g. `%5B`/`%5D`
//!    for `[`/`]`). Only the positional form `//elem[N]` is supported, where `N` is the 1-based
//!    ordinal of the node among **element** nodes of that file, in document order — the same count
//!    `load` assigns as `element_ordinal` (`src/ir/durable_id.rs`). `elem` is read but not checked
//!    against the target node's `element_name`: the pointer syntax gives no guarantee the author
//!    kept it in sync with a reordered tree, and the ordinal is the authoritative part. Anything
//!    else inside `xpath(...)` (an axis, a predicate that is not a bare integer, more than one
//!    step) does not parse and resolves to `unresolved_reason = "malformed"`.
//! 3. `#nil` (any pointer with an empty file part before `#`) — a **declared absence**: the driving
//!    file asserts that this witness has no node at this alignment position. It is not a failure to
//!    resolve, so `node_id` and `unresolved_reason` both stay NULL — the same "not yet resolved"
//!    NULL that a freshly loaded cell carries, which is exactly right: there is nothing to resolve.
//!
//! # Idempotence and order-independence
//!
//! [`resolve`] re-derives every cell's resolution from `pointer_text`
//! alone on every call — it never trusts a `node_id` a previous run
//! left behind. That is what lets a driving file be loaded before its
//! witness files are loaded: the first `resolve` leaves every non-`#nil`
//! cell unresolved (`file_not_bound` or `no_such_file`), and a later
//! `resolve` — run after load, with no change to `driven_cell` itself —
//! picks up the newly loaded nodes and resolves them, because it
//! re-reads `pointer_text` rather than skipping already-visited rows.
//!
//! # Performance
//!
//! A per-cell SQL lookup is index-served (measured: `source_files` by
//! `original_path` and `nodes` by `(source_file_id, xml_id)` both hit
//! their covering index), but the Bibles corpus is 139k cells over 6
//! files, and 139k round-trip lookups is the wrong shape regardless.
//! Instead this module resolves one **file** at a time: for every
//! distinct file a window's pointers name, it pulls that file's
//! `(xml_id -> node_id)` map in one query (measured 24ms for 24,961
//! ids on the real corpus) plus, lazily, its ordered list of element
//! `node_id`s for the `xpath()` ordinal form — then resolves every
//! cell against the in-memory maps. Six queries per corpus, not 139k.

use std::collections::HashMap;

use rusqlite::{params, Connection};

use super::error::IrError;
use super::types::ViewId;

/// Why a `driven_cell` failed to resolve. A closed set — the diagnostics
/// panel groups by it, so a free-text reason would break grouping.
/// Distinct from [`crate::ir::resolve`]'s unresolved reasons: a
/// driving-file pointer is scoped to one already-named file, so the
/// two-stage rel/root cross-file ambiguity that module handles does
/// not arise here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnresolvedReason {
    /// `source_files` has a row for the named `original_path`, but it
    /// is not bound to this view's `view_files` under `kind = 'tei'`
    /// — the driving file names a witness the view has not (yet, or
    /// no longer) adopted.
    FileNotBound,
    /// No `source_files` row has this `original_path` at all.
    NoSuchFile,
    /// A witness's edition file is not in the loaded state.
    NotLoaded,
    /// The file resolved, but the `xml_id` or `xpath()` ordinal named
    /// inside it did not match any node.
    NoSuchNode,
    /// `pointer_text` does not parse as any known pointer form.
    Malformed,
}

impl UnresolvedReason {
    pub fn as_str(self) -> &'static str {
        match self {
            UnresolvedReason::FileNotBound => "file_not_bound",
            UnresolvedReason::NoSuchFile => "no_such_file",
            UnresolvedReason::NotLoaded => "not_loaded",
            UnresolvedReason::NoSuchNode => "no_such_node",
            UnresolvedReason::Malformed => "malformed",
        }
    }
}

/// Outcome of one [`resolve`] call: how many cells landed in each
/// resolution outcome, and whether anything moved.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResolveReport {
    /// Cells whose pointer resolved to a `node_id`.
    pub resolved: u64,
    /// Cells whose pointer was a declared absence (`#nil`). Not a
    /// failure — kept separate from `unresolved` so the report cannot
    /// be misread as "resolved / broken" when a third, deliberate
    /// outcome exists.
    pub absent: u64,
    /// Cells that failed to resolve, by [`UnresolvedReason`]. A
    /// `BTreeMap` (not `HashMap`) so the report's iteration order is
    /// deterministic for callers that render it directly. The
    /// per-cell reasons themselves live in `driven_cell.unresolved_reason`.
    pub unresolved_by_reason: std::collections::BTreeMap<&'static str, u64>,
    /// Whether this run's resolution differs from what was already
    /// stored, for at least one cell. A caller that needs to bump
    /// `views.cache_generation` on a real change (but not on a no-op
    /// re-resolve) reads this rather than re-deriving it — see
    /// `pipeline::rebuild_project_derived`.
    pub changed: bool,
}

impl ResolveReport {
    /// Total cells that did not resolve, across every reason —
    /// `absent` cells are excluded (see their field doc).
    pub fn unresolved_total(&self) -> u64 {
        self.unresolved_by_reason.values().sum()
    }
}

/// A file's resolved id maps, built once and reused for every cell
/// that names it.
pub struct FileIndex {
    source_file_id: i64,
    /// `xml_id -> node_id`, for the `path#xml_id` form. Built from
    /// every node in the file with a non-NULL `xml_id` — including
    /// collided ones (`xml_id_collision != 0`), which keep their
    /// suffixed, non-colliding stored value, so this map has no
    /// ambiguity to resolve.
    by_xml_id: HashMap<String, i64>,
    /// Element `node_id`s in document order, 1-based via `[N-1]`, for
    /// the `xpath(//elem[N])` ordinal form. Built lazily — most
    /// driving files use the `xml_id` form exclusively — the first
    /// `xpath()` pointer naming this file triggers the one query that
    /// fills it.
    ordinals: Option<Vec<i64>>,
}

/// Resolution outcome for a file named by a pointer, before the
/// `xml_id` / ordinal lookup runs.
enum FileLookup<'a> {
    Bound(&'a mut FileIndex),
    Unresolved(UnresolvedReason),
}

/// One cell's resolution outcome, before it is written back.
pub enum Outcome {
    Absent,
    Resolved(i64),
    Unresolved(UnresolvedReason),
}

pub fn resolve_one(
    conn: &Connection,
    pointer_text: &str,
    file_cache: &mut HashMap<String, Option<FileIndex>>,
) -> Result<Outcome, IrError> {
    // Form 3: declared absence. Any `#`-only value (empty file part)
    // — `#nil` is the documented spelling, but the file part being
    // empty is the actual test, so any `#fragment` with no path names
    // an absence rather than a lookup.
    let Some((path, fragment)) = pointer_text.split_once('#') else {
        return Ok(Outcome::Unresolved(UnresolvedReason::Malformed));
    };
    if path.is_empty() {
        return Ok(Outcome::Absent);
    }

    let lookup = load_file_index(conn, path, file_cache)?;
    let index = match lookup {
        FileLookup::Unresolved(reason) => return Ok(Outcome::Unresolved(reason)),
        FileLookup::Bound(index) => index,
    };

    // Form 2: xpath() ordinal pointer scheme.
    // The `xpath(` prefix decides the form, not the whole well-formed
    // `xpath(…)` shape: an unterminated payload is a malformed pointer
    // of this form, never a plain `xml:id` that happens to start with
    // "xpath(". Falling through would report it as `no_such_node` —
    // telling the operator the target is missing when the syntax is
    // what is wrong — and would mis-resolve outright against a node
    // whose `@xml:id` was that literal string.
    if let Some(after_prefix) = fragment.strip_prefix("xpath(") {
        let Some(inner) = after_prefix.strip_suffix(')') else {
            return Ok(Outcome::Unresolved(UnresolvedReason::Malformed));
        };
        let decoded = urlencoding::decode(inner).map_err(|_| ()).ok().map(|c| c.into_owned());
        let Some(decoded) = decoded else {
            return Ok(Outcome::Unresolved(UnresolvedReason::Malformed));
        };
        let Some(ordinal) = parse_positional_xpath(&decoded) else {
            return Ok(Outcome::Unresolved(UnresolvedReason::Malformed));
        };
        let ordinals = load_ordinals(conn, index)?;
        return Ok(match ordinals.get(ordinal - 1) {
            Some(&node_id) => Outcome::Resolved(node_id),
            None => Outcome::Unresolved(UnresolvedReason::NoSuchNode),
        });
    }

    // Form 1: plain `path#xml_id`.
    match index.by_xml_id.get(fragment) {
        Some(&node_id) => Ok(Outcome::Resolved(node_id)),
        None => Ok(Outcome::Unresolved(UnresolvedReason::NoSuchNode)),
    }
}

/// Resolve `path` to its bound, loaded [`FileIndex`], building and
/// caching it on first use. Returns the reason a caller should record
/// when the file is not usable yet, without building any map for it.
fn load_file_index<'c>(
    conn: &Connection,
    path: &str,
    file_cache: &'c mut HashMap<String, Option<FileIndex>>,
) -> Result<FileLookup<'c>, IrError> {
    if !file_cache.contains_key(path) {
        let entry = build_file_index(conn, path)?;
        file_cache.insert(path.to_string(), entry);
    }
    Ok(match file_cache.get_mut(path).unwrap() {
        Some(index) => FileLookup::Bound(index),
        None => FileLookup::Unresolved(reason_for_unusable_file(conn, path)?),
    })
}

/// Build a file's `xml_id -> node_id` map, or `None` if the file is
/// not a usable resolution target (not registered, not bound to any
/// view as `kind = 'tei'`, or not yet loaded).
///
/// Deliberately does not scope the `view_files` bound-check to the
/// driving file's own view: a driving file's pointers name witnesses
/// by their corpus path, and a witness only becomes resolvable once
/// *some* view has bound and loaded it — same as every other
/// cross-file reference in this codebase (`ir::resolve`'s cross-file
/// branch resolves against `source_files` alone, not per-view).
fn build_file_index(conn: &Connection, path: &str) -> Result<Option<FileIndex>, IrError> {
    let source_file_id: Option<i64> = conn
        .query_row("SELECT id FROM source_files WHERE original_path = ?1", params![path], |r| {
            r.get(0)
        })
        .ok();
    let Some(source_file_id) = source_file_id else {
        return Ok(None);
    };

    let bound: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM view_files WHERE source_file_id = ?1 AND kind = 'tei')",
        params![source_file_id],
        |r| r.get(0),
    )?;
    if !bound {
        return Ok(None);
    }

    let loaded: bool = conn.query_row(
        "SELECT loaded_at IS NOT NULL FROM source_files WHERE id = ?1",
        params![source_file_id],
        |r| r.get(0),
    )?;
    if !loaded {
        return Ok(None);
    }

    // The full id map in one query: measured 24ms for 24,961 ids on
    // the real Bibles corpus, versus 139k individual lookups across
    // the whole driving file. `idx_nodes_xmlid_per_file` covers this
    // exactly (source_file_id, xml_id).
    let mut stmt = conn.prepare("SELECT xml_id, id FROM nodes WHERE source_file_id = ?1 AND xml_id IS NOT NULL")?;
    let by_xml_id: HashMap<String, i64> = stmt
        .query_map(params![source_file_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<_, _>>()?;

    if by_xml_id.is_empty() {
        // Bound and marked loaded, but zero nodes — load ran on an
        // empty/degenerate file, or hasn't actually populated `nodes`
        // yet. Either way there is nothing here to resolve against.
        let has_any_node: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM nodes WHERE source_file_id = ?1)",
            params![source_file_id],
            |r| r.get(0),
        )?;
        if !has_any_node {
            return Ok(None);
        }
    }

    Ok(Some(FileIndex { source_file_id, by_xml_id, ordinals: None }))
}

/// Distinguish why [`build_file_index`] returned `None`, for the
/// caller's `unresolved_reason`. Re-reads the two flags rather than
/// threading them back out of `build_file_index`'s `Option`, because
/// this path only runs once per distinct unresolved file (cached by
/// [`load_file_index`]), not once per cell.
fn reason_for_unusable_file(conn: &Connection, path: &str) -> Result<UnresolvedReason, IrError> {
    let row: Option<bool> = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM view_files vf WHERE vf.source_file_id = sf.id \
             AND vf.kind = 'tei') \
             FROM source_files sf WHERE original_path = ?1",
            params![path],
            |r| r.get(0),
        )
        .ok();
    Ok(match row {
        None => UnresolvedReason::NoSuchFile,
        Some(false) => UnresolvedReason::FileNotBound,
        // Bound but `build_file_index` still returned `None`: either
        // not loaded yet, or loaded with zero nodes.
        Some(true) => UnresolvedReason::NotLoaded,
    })
}

/// Fill and return a file's element-ordinal list, building it on first
/// use (most driving files never need it — only `xpath()` pointers do).
///
/// Ordered by `doc_order` with `element_name IS NOT NULL`, never
/// `kind = 'element'`: this repo has a measured index trap where
/// `WHERE kind = 'element'` defeats `idx_nodes_source_doc_order`
/// (477ms vs 6ms on the full corpus), because `kind` is not the
/// index's leading column and the planner falls back to a full scan.
/// `element_name IS NOT NULL` is equivalent for this schema (only
/// element nodes carry a non-NULL `element_name`) and keeps the
/// planner on the index.
fn load_ordinals<'i>(conn: &Connection, index: &'i mut FileIndex) -> Result<&'i [i64], IrError> {
    if index.ordinals.is_none() {
        let mut stmt = conn.prepare(
            "SELECT id FROM nodes INDEXED BY idx_nodes_source_doc_order \
             WHERE source_file_id = ?1 AND element_name IS NOT NULL \
             ORDER BY doc_order",
        )?;
        let ids: Vec<i64> = stmt
            .query_map(params![index.source_file_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        index.ordinals = Some(ids);
    }
    Ok(index.ordinals.as_deref().unwrap())
}

/// Parse the positional form `//elem[N]` out of an already-decoded
/// `xpath()` payload. `elem` may be any NCName-shaped element name
/// (unchecked against the target — see the module doc); `N` must be a
/// bare positive integer. Any other shape (an axis step, a
/// non-integer predicate, more than one `/`-step) is not supported and
/// returns `None`, which the caller reports as `malformed`.
pub fn parse_positional_xpath(expr: &str) -> Option<usize> {
    let rest = expr.strip_prefix("//")?;
    let open = rest.find('[')?;
    let (name, bracket) = rest.split_at(open);
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    let inner = bracket.strip_prefix('[')?.strip_suffix(']')?;
    if inner.is_empty() || !inner.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n: usize = inner.parse().ok()?;
    if n == 0 {
        return None;
    }
    Some(n)
}

/// Whether a `file_driven` view can be read, and if not, why.
///
/// Three states the unit count alone cannot tell apart: a view with no
/// driving file, one whose file declared nothing, and one whose file
/// declared windows that no pointer resolves. Only the first two are
/// legitimately empty; the third is a fault, and a presenter that
/// drops all three treats a broken file as a deliberate non-publish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GridHealth {
    /// No driving file loaded. The view exists but has nothing to say
    /// yet — the state a view sits in between creation and its first
    /// load.
    NotLoaded,
    /// A driving file is loaded and declared no windows at all.
    DeclaredNothing,
    /// Windows are declared and at least one cell resolves.
    Readable { windows: u64 },
    /// Windows are declared, but not one cell resolved to a node.
    /// Every column would paint empty, so the grid is structurally
    /// present and materially blank.
    NothingResolved { windows: u64, cells: u64 },
}

impl GridHealth {
    /// Whether the reader has something to read.
    pub fn is_readable(&self) -> bool {
        matches!(self, GridHealth::Readable { .. })
    }
}

/// Classify a `file_driven` view's grid.
///
/// Reads counts rather than the grid itself: the presenter asks this
/// once per view when building its index, and a view can hold six
/// figures of cells.
pub fn grid_health(conn: &Connection, view_id: ViewId) -> Result<GridHealth, IrError> {
    if super::driving_file::get_registry(conn, view_id)?.is_none() {
        return Ok(GridHealth::NotLoaded);
    }

    let windows: u64 = conn.query_row(
        "SELECT COUNT(*) FROM driven_window WHERE view_id = ?1",
        params![view_id.0],
        |r| r.get::<_, i64>(0).map(|n| n as u64),
    )?;
    if windows == 0 {
        return Ok(GridHealth::DeclaredNothing);
    }

    // A declared absence is a resolution, not a failure — a cell the
    // driving file says is deliberately empty. Only a cell that
    // reached a node counts as something to read.
    let resolved: u64 = conn.query_row(
        "SELECT COUNT(*) FROM driven_cell WHERE view_id = ?1 AND node_id IS NOT NULL",
        params![view_id.0],
        |r| r.get::<_, i64>(0).map(|n| n as u64),
    )?;
    if resolved > 0 {
        return Ok(GridHealth::Readable { windows });
    }

    let cells: u64 =
        conn.query_row("SELECT COUNT(*) FROM driven_cell WHERE view_id = ?1", params![view_id.0], |r| {
            r.get::<_, i64>(0).map(|n| n as u64)
        })?;
    Ok(GridHealth::NothingResolved { windows, cells })
}
