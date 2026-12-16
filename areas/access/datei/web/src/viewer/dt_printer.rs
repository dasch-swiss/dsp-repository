//! The DaTEI Table printer — the rule-based painter that renders a
//! `Table`-kind page-setup slot.
//!
//! # What it paints
//!
//! A table is a declarative template: a scope plus ordered rows
//! (rules), each with ordered cells (fields). The printer resolves the
//! scope at the current reading position, scans it once, and paints
//! **only what a rule matches** — content no row matches is not
//! emitted. That is the inverse of the picker-slot path, which renders
//! a subtree and lets CSS decide what shows.
//!
//! # The event stream
//!
//! Every row is checked against every candidate node; every match
//! fires. There is no first-match-wins and no conflict resolution, so
//! one node can fire several rows and nested matches paint their
//! content more than once — a legal, documented outcome of the rules.
//!
//! In a restricted table of a split view, the candidates are the elements
//! present in the chunk: those that start inside it with a leaf in it, and
//! the enclosing ancestors that start inside the table's scope, which fire
//! first. Milestones carried into the chunk fire before both.
//!
//! Firings are ordered by `(file sort_index, doc_order, row_index)`:
//! document order across the scope, with the file's bind order first
//! (`doc_order` is only per-file unique), and ties on one node broken
//! by the row's position in the table. Row order is therefore the
//! ordering control — there is no separate priority.
//!
//! # Firing
//!
//! Each firing emits one row container; each cell whose guard passes
//! emits one cell container. A cell whose guard fails emits nothing at
//! all (the cells after it move up); a cell with an empty value emits
//! an empty — but present and stylable — cell. The table container is
//! emitted whenever the table guard passes, even with zero firings.
//!
//! # Errors never reach the reader
//!
//! A filter or condition that fails to compile, or a condition that
//! errors or returns a non-boolean at evaluation, is treated as "does
//! not match" / "does not paint" (see
//! [`crate::processing::dt_condition`]). The printer has no error
//! surface of its own beyond a genuine DB failure.
//!
//! # Emission
//!
//! Row/cell containers are neutral `div`/`span` elements carrying
//! `datei-table-*` marker classes — never `tei-*`, never `data-*`, so the
//! behaviour projection cannot touch them. A `node` value part renders
//! the matched element through the shared emitter
//! ([`render_events_to_html_dedup`]) with the page's `id`-uniqueness
//! set and its load marker classes, so `data-behaviour` and
//! Elements-tab styling hold inside cells exactly as elsewhere, and
//! with milestone propagation seeded from before the matched node. In a
//! restricted table of a split view the `node` part paints the candidate
//! reconstructed over the chunk's range, stamped from the milestones in
//! force at the painting's start; a carried-in milestone paints whole.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::carried_query::GroupStates;
use super::toc_filter::{html_text, narrow_outline, outline_parents, Narrowed, TocFilter};
use crate::ir::dt_tables::{self, DtTableDef};
use crate::ir::error::IrError;
use crate::ir::nav_prepared::{self, PreparedRow, PreparedTable, ARIA_MARK, CLASS_MARK, ROOT_MARK, SUFFIX_MARK};
use crate::ir::types::{DtTableId, NodeId, ViewId};
use crate::prefix::{LINK_CURRENT_CLASS, TABLE_CLASS, TABLE_PREFIX};
use crate::processing::dom_generator_ir::{attr_escape, MarkMap};
use crate::processing::substitution::RealisationRender;
use crate::viewer::dt_paint::{paint_table, Read, ReadCursor, ReadResult, TablePaint};
use crate::viewer::entity_links::EntityLinkCtx;
use crate::viewer::reference_links::ReferenceCtx;
use crate::viewer::table_reads::TableReads;
use crate::ReadHandle;

/// The request's query parameters, as `param(…)` in a condition reads
/// them.
///
/// Per-request view state, never configuration — each surface parses
/// its own query string and passes the map in as plain data, the same
/// way [`crate::viewer::HighlightSpec`] and `value_variants` reach the
/// render path, so the viewer stays free of `axum` and of app state.
/// Both surfaces build it from the request overlaid with the resolved
/// reader toggles ([`crate::viewer::carried_query::CarriedQuery::overlay`]),
/// which is what makes a `param(…)` condition evaluate identically in the
/// preview and the presenter.
#[derive(Debug, Default, Clone)]
pub struct RequestParams(pub Arc<HashMap<String, String>>);

impl RequestParams {
    /// Build from a decoded query-string map.
    pub fn from_query_map(q: &HashMap<String, String>) -> Self {
        Self(Arc::new(q.clone()))
    }
}

/// Per-request inputs the printer needs beyond the table definition.
pub struct DtRenderCtx<'a> {
    pub view_id: ViewId,
    /// The chunk this cell is rendered for, when the view pages chunks.
    /// `None` on a view whose units span every file: there is no single
    /// node to narrow by, so the table keeps its own scope.
    pub chunk_root: Option<NodeId>,
    /// Query parameters of the request, for `param(…)` in conditions.
    pub params: RequestParams,
    /// What the request substitutes, resolved once for the request.
    pub realisation: &'a RealisationRender,
    /// The page-wide HTML-`id` uniqueness set: a durable id is emitted
    /// on a node's first paint per page.
    pub emitted_ids: &'a mut HashSet<String>,
    /// The hits a landing marks, drawn into the text a file-driven grid's
    /// node parts paint.
    pub marks: Option<&'a MarkMap>,
    /// The page's entity links, for the elements a `node` part paints.
    pub links: Option<&'a EntityLinkCtx<'a>>,
    /// The page's reference links, for the elements a `node` part paints.
    pub references: Option<&'a ReferenceCtx<'a>>,
    /// The displayed unit's position in the view's display order: a
    /// chunk index on a `file_based` view, a unit index on any other
    /// kind.
    pub position: usize,
    /// The reading state a link carries (`&hide=…&hide-slot=…`), appended
    /// to every unit link; empty when nothing is carried.
    pub carried_suffix: &'a str,
}

/// How the panel paints an outline table's groups: each branch's disclosure
/// is a link, and only an open branch paints its children. With a filter,
/// only the rows it keeps are painted.
pub struct PanelGroups<'a> {
    pub states: &'a GroupStates,
    /// The reading URL, without a fragment, with the group `key` opened
    /// (`true`) or closed.
    pub toggle_href: &'a dyn Fn(&str, bool) -> String,
    /// Read before a group's own name on its toggle ("Entries of").
    pub toggle_label: &'a str,
    /// The term narrowing the rows, when the reader set one.
    pub filter: Option<&'a TocFilter>,
    /// Whether the filter kept a row of the painted table.
    matched: Cell<bool>,
}

impl<'a> PanelGroups<'a> {
    pub fn new(
        states: &'a GroupStates,
        toggle_href: &'a dyn Fn(&str, bool) -> String,
        toggle_label: &'a str,
        filter: Option<&'a TocFilter>,
    ) -> Self {
        PanelGroups {
            states,
            toggle_href,
            toggle_label,
            filter,
            matched: Cell::new(true),
        }
    }

    /// Whether the table painted with these groups showed a row: always
    /// without a filter, else when the filter kept one.
    pub fn matched(&self) -> bool {
        self.matched.get()
    }
}

/// Render a `Table`-kind slot's cell body. Returns the HTML that goes
/// inside the grid cell (the caller owns the cell wrapper).
///
/// A table that no longer exists, or whose guard fails, contributes
/// nothing.
pub fn render_table_cell(
    conn: &ReadHandle<'_>,
    table_id: DtTableId,
    ctx: &mut DtRenderCtx<'_>,
) -> Result<String, IrError> {
    render_table(conn, table_id, ctx, None, false)
}

/// [`render_table_cell`] for the presenter: the rows prepared at rebuild
/// when there are any ([`apply_prepared_table`]), the live paint
/// otherwise. Only a surface over an immutable snapshot may call it.
pub fn render_table_cell_prepared(
    conn: &ReadHandle<'_>,
    table_id: DtTableId,
    ctx: &mut DtRenderCtx<'_>,
) -> Result<String, IrError> {
    render_table(conn, table_id, ctx, None, true)
}

/// [`render_table_cell`] for the panel: an outline's groups open and close
/// by link.
pub fn render_panel_table_cell(
    conn: &ReadHandle<'_>,
    table_id: DtTableId,
    ctx: &mut DtRenderCtx<'_>,
    groups: &PanelGroups<'_>,
) -> Result<String, IrError> {
    render_table(conn, table_id, ctx, Some(groups), false)
}

/// [`render_panel_table_cell`] for the presenter, as
/// [`render_table_cell_prepared`].
pub fn render_panel_table_cell_prepared(
    conn: &ReadHandle<'_>,
    table_id: DtTableId,
    ctx: &mut DtRenderCtx<'_>,
    groups: &PanelGroups<'_>,
) -> Result<String, IrError> {
    render_table(conn, table_id, ctx, Some(groups), true)
}

fn render_table(
    conn: &ReadHandle<'_>,
    table_id: DtTableId,
    ctx: &mut DtRenderCtx<'_>,
    groups: Option<&PanelGroups<'_>>,
    prepared: bool,
) -> Result<String, IrError> {
    if prepared {
        let (emitted, references) = (&*ctx.emitted_ids, ctx.references);
        if let Some(table) = nav_prepared::load_table(conn, ctx.view_id, table_id, ctx.position, |head| {
            prepared_table_fits(head, emitted, references)
        })? {
            return Ok(apply_fitting(
                &table,
                ctx.position,
                ctx.carried_suffix,
                groups,
                ctx.emitted_ids,
                ctx.links,
            ));
        }
    }
    let Some(def) = dt_tables::get_definition(conn, table_id)? else {
        return Ok(String::new());
    };
    let table = prepare_table(
        conn,
        ctx.view_id,
        &def,
        ctx.chunk_root,
        ctx.position,
        &ctx.params,
        ctx.realisation,
        ctx.emitted_ids,
        ctx.links,
        ctx.references,
    )?;
    Ok(apply_table(
        &table,
        ctx.position,
        ctx.carried_suffix,
        groups,
        ctx.emitted_ids,
        ctx.links,
    ))
}

/// A prepared table's markup for the unit at `position`, as
/// [`render_table_cell`] paints it; `None` when the rows cannot stand for
/// this page, so the caller paints live: a cell paints a `node` part whose
/// reference link the page decides, or the page already holds an HTML id
/// the rows claim. The ids the rows claim are then the page's.
pub fn apply_prepared_table(
    table: &PreparedTable,
    position: usize,
    carried_suffix: &str,
    groups: Option<&PanelGroups<'_>>,
    emitted_ids: &mut HashSet<String>,
    links: Option<&EntityLinkCtx<'_>>,
    references: Option<&ReferenceCtx<'_>>,
) -> Option<String> {
    prepared_table_fits(table, emitted_ids, references)
        .then(|| apply_fitting(table, position, carried_suffix, groups, emitted_ids, links))
}

/// Whether the rows of `table` can stand for a page holding `emitted_ids`,
/// `references`; reads only the table's header.
fn prepared_table_fits(
    table: &PreparedTable,
    emitted_ids: &HashSet<String>,
    references: Option<&ReferenceCtx<'_>>,
) -> bool {
    let reference_decided = table.reference_bound && references.is_some();
    !reference_decided && !table.claimed_ids.iter().any(|id| emitted_ids.contains(id))
}

/// [`apply_table`] for rows that [`prepared_table_fits`]: the ids they
/// claim become the page's.
fn apply_fitting(
    table: &PreparedTable,
    position: usize,
    carried_suffix: &str,
    groups: Option<&PanelGroups<'_>>,
    emitted_ids: &mut HashSet<String>,
    links: Option<&EntityLinkCtx<'_>>,
) -> String {
    emitted_ids.extend(table.claimed_ids.iter().cloned());
    apply_table(table, position, carried_suffix, groups, emitted_ids, links)
}

/// Paint `def` for the unit at `position` into rows, ready for [`apply_table`]: `datei_store`
/// reads the table ([`TableReads`]), `datei_core` paints it ([`paint_table`]). A first painting
/// records the reads it needs, over a copy of the page's ids so both paintings ask the same; the
/// store answers them, the page's reference links join each node that claims its ids, and the
/// second painting claims the page's ids.
///
/// `chunk_root` is the unit's root when the view pages chunks, `None` when it does not.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_table(
    db: &ReadHandle<'_>,
    view_id: ViewId,
    def: &DtTableDef,
    chunk_root: Option<NodeId>,
    position: usize,
    params: &RequestParams,
    realisation: &RealisationRender,
    emitted_ids: &mut HashSet<String>,
    links: Option<&EntityLinkCtx<'_>>,
    references: Option<&ReferenceCtx<'_>>,
) -> Result<PreparedTable, IrError> {
    let mut reads = TableReads::read(db, view_id, def, chunk_root, position, Arc::clone(&params.0), realisation)?;
    let mut record = ReadCursor::record();
    paint_table(&table_paint(def, &reads), &mut emitted_ids.clone(), &mut record)?;
    let mut answers = reads.answer(db, record.into_reads(), links)?;
    join_references(db, references, &mut answers)?;
    Ok(paint_table(
        &table_paint(def, &reads),
        emitted_ids,
        &mut ReadCursor::replay(answers),
    )?)
}

/// Adds the page's reference links to every answered node that claims its ids, beside its entity
/// links, as a text slot links its elements.
pub(crate) fn join_references(
    db: &ReadHandle<'_>,
    references: Option<&ReferenceCtx<'_>>,
    answers: &mut [(Read, ReadResult)],
) -> Result<(), IrError> {
    let Some(references) = references else {
        return Ok(());
    };
    for (read, answer) in answers {
        if let (Read::Node { claim_ids: true, .. }, ReadResult::Node(node)) = (&*read, answer) {
            let refs = references.link_map(db, &node.events, &node.markers)?;
            node.link_map.get_or_insert_with(HashMap::new).extend(refs);
        }
    }
    Ok(())
}

fn table_paint<'a>(def: &'a DtTableDef, reads: &'a TableReads) -> TablePaint<'a> {
    TablePaint {
        def,
        compiled: &reads.compiled,
        env: &reads.env,
        firings: &reads.firings,
        unit_positions: &reads.unit_positions,
        clip: reads.clip,
        reference_rows: None,
        triggers: &reads.triggers,
    }
}

/// A prepared table as HTML for the unit at `position`: the current
/// entries marked, the carried suffix in the unit links, an outline's
/// groups open or closed, the page's project root in the entity links, and
/// the empty marker.
pub(crate) fn apply_table(
    table: &PreparedTable,
    position: usize,
    carried_suffix: &str,
    groups: Option<&PanelGroups<'_>>,
    emitted_ids: &mut HashSet<String>,
    links: Option<&EntityLinkCtx<'_>>,
) -> String {
    if !table.guard {
        return String::new();
    }
    let earlier_current = earlier_current_entry(&table.rows, position);
    // The suffix is URL-encoded, so it reads the same escaped as text or
    // as an attribute value.
    let suffix = attr_escape(carried_suffix);
    let root = attr_escape(links.map_or("", |links| links.project_root()));
    let rows: Vec<PaintedRow> = table
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let current = if row.unit_pos == Some(position) {
                Some(CurrentAs::Page)
            } else if earlier_current == Some(index) {
                Some(CurrentAs::Location)
            } else {
                None
            };
            let (class, aria) = match current {
                Some(current) => (
                    format!(" class=\"{LINK_CURRENT_CLASS}\""),
                    format!(" aria-current=\"{}\"", current.aria()),
                ),
                None => (String::new(), String::new()),
            };
            PaintedRow {
                row_token: row.row_token.clone(),
                level: row.level,
                current: current.is_some(),
                durable_id: row.durable_id.clone(),
                cells: row
                    .cells
                    .iter()
                    .map(|(n, body)| {
                        let body = if body.contains([SUFFIX_MARK, CLASS_MARK, ARIA_MARK, ROOT_MARK]) {
                            body.replace(SUFFIX_MARK, &suffix)
                                .replace(ROOT_MARK, &root)
                                .replace(CLASS_MARK, &class)
                                .replace(ARIA_MARK, &aria)
                        } else {
                            body.clone()
                        };
                        (*n, body)
                    })
                    .collect(),
            }
        })
        .collect();

    let name = &table.name;
    let table_class = TABLE_CLASS;
    let mut out = format!("<div class=\"{table_class} {table_class}-{name}\">");
    let filter = groups.and_then(|groups| groups.filter);
    let matches: Option<Vec<bool>> = filter.map(|filter| rows.iter().map(|row| filter.keeps(&row.text())).collect());
    if rows.iter().any(|row| row.level.is_some()) {
        out.push_str(&outline_html(name, &rows, emitted_ids, groups, matches.as_deref()));
    } else {
        for (i, row) in rows.iter().enumerate() {
            if matches.as_ref().is_none_or(|matches| matches[i]) {
                out.push_str(&row.html(None));
            }
        }
    }
    if let (Some(groups), Some(matches)) = (groups, &matches) {
        groups.matched.set(matches.contains(&true));
    }
    // Case (c): guard passed, scope resolved, but nothing matched here.
    // An inert marker, hidden by default and revealed only under the
    // Configurator's (dsp-incubator) `.dt-inspect`. Whitespace-free so the presenter's
    // layout is byte-for-byte unchanged.
    if rows.is_empty() {
        // `data-table` sits in a double-quoted attribute and the name is
        // operator-supplied.
        let name_attr = attr_escape(name);
        out.push_str(&format!("<div class=\"{TABLE_PREFIX}empty\" data-table=\"{name_attr}\"></div>"));
    }
    out.push_str("</div>");
    out
}

/// In an outline table (any row has a level) whose displayed unit holds no
/// entry, the last row that resolves to a unit on the closest earlier unit:
/// the section the unit belongs to. `None` when the displayed unit holds an
/// entry, when no entry precedes it, and for every other table.
fn earlier_current_entry(rows: &[PreparedRow], position: usize) -> Option<usize> {
    let outline = rows.iter().any(|row| row.level.is_some());
    // The closest unit at or before the displayed one, and its last row.
    let mut best: Option<(usize, usize)> = None;
    for (index, row) in rows.iter().enumerate() {
        if row.durable_id.is_none() {
            continue;
        }
        match row.unit_pos {
            Some(at) if at <= position && best.is_none_or(|(closest, _)| at >= closest) => {
                best = Some((at, index));
            }
            _ => {}
        }
    }
    match best {
        Some((closest, index)) if outline && closest < position => Some(index),
        _ => None,
    }
}

/// One firing's painted row, before the table's markup is assembled.
struct PaintedRow {
    row_token: String,
    /// The row definition's level; set on every row or on none.
    level: Option<i64>,
    /// Whether the firing's node lies in the displayed unit.
    current: bool,
    /// The firing node's durable id: a group's key when it has one.
    durable_id: Option<String>,
    /// Each painted cell's 1-based number and body.
    cells: Vec<(usize, String)>,
}

/// The ids a branch row carries: its own, and one per cell so the
/// `<summary>` can be labelled by the cells' text.
struct BranchIds {
    row: String,
    cells: Vec<String>,
}

impl PaintedRow {
    /// The text a reader sees of the row's cells.
    fn text(&self) -> String {
        self.cells.iter().map(|(_, body)| html_text(body)).collect::<Vec<_>>().join(" ")
    }

    /// The row's `<div>`; `ids` is given for a branch row.
    fn html(&self, ids: Option<&BranchIds>) -> String {
        let id_attr = |id: Option<&String>| id.map_or(String::new(), |id| format!(" id=\"{id}\""));
        let cells: String = self
            .cells
            .iter()
            .enumerate()
            .map(|(k, (n, body))| {
                let id = id_attr(ids.map(|ids| &ids.cells[k]));
                format!(
                    "<span class=\"{TABLE_PREFIX}cell {TABLE_PREFIX}cell-{}-{n}\"{id}>{body}</span>",
                    self.row_token
                )
            })
            .collect();
        format!(
            "<div class=\"{TABLE_PREFIX}row {TABLE_PREFIX}row-{}\"{}>{cells}</div>",
            self.row_token,
            id_attr(ids.map(|ids| &ids.row))
        )
    }
}

/// `base`, or `base` with the first free numeric suffix (`-2`, `-3`, …),
/// claimed in the screen-wide set.
fn claim_unique_id(base: String, emitted_ids: &mut HashSet<String>) -> String {
    let mut id = base.clone();
    let mut n = 2;
    while !emitted_ids.insert(id.clone()) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// The rows as a nested outline. Each row nests under the closest
/// preceding row of a lower level; a row with none is top-level. A row
/// with children is a `datei-table-branch`: its row, then a `<details>`
/// holding the children, opened when a current entry is in its subtree.
/// The `<summary>` is only the disclosure control, labelled by the row's
/// cells: its `aria-labelledby` lists their ids, which a screen reader
/// joins with spaces. Branch ids are claimed page-wide.
///
/// With `groups` (the panel), the disclosure is a link instead: it holds
/// the reading URL with the branch opened or closed, landing on the branch,
/// and only an open branch paints its children. A branch is open, unless
/// the reader closed it, when they opened it or it holds the current entry;
/// every branch has its toggle. Its key is its node's
/// durable id (stable across units even when a restricted table paints
/// different rows per unit), else its row's position among the painted rows.
///
/// With `matches` (each row's text against the panel's filter), a row is
/// painted only as [`narrow_outline`] keeps it, and a branch holding a match
/// is open ([`Narrowed::open`]).
fn outline_html(
    token: &str,
    rows: &[PaintedRow],
    emitted_ids: &mut HashSet<String>,
    groups: Option<&PanelGroups<'_>>,
    matches: Option<&[bool]>,
) -> String {
    let parent = outline_parents(rows.iter().map(|row| row.level.unwrap_or(0)));
    let narrowed = match matches {
        Some(matches) => narrow_outline(&parent, matches),
        None => vec![Narrowed::Shown; rows.len()],
    };
    let mut has_children = vec![false; rows.len()];
    let mut holds_current: Vec<bool> = rows.iter().map(|row| row.current).collect();
    for i in (0..rows.len()).rev() {
        if let Some(p) = parent[i] {
            has_children[p] = true;
            holds_current[p] |= holds_current[i];
        }
    }
    let group_key = |i: usize| {
        rows[i]
            .durable_id
            .as_deref()
            .filter(|id| !id.contains(','))
            .map_or_else(|| format!("r{i}"), str::to_string)
    };
    // Whether each branch paints its children; a row under a closed branch
    // is not painted.
    let mut open = vec![true; rows.len()];
    let mut shown = vec![true; rows.len()];
    for i in 0..rows.len() {
        if let Some(groups) = groups {
            open[i] = narrowed[i].open(groups.states, &group_key(i), holds_current[i]);
        }
        shown[i] = narrowed[i].shown();
        if let Some(p) = parent[i] {
            shown[i] &= shown[p] && open[p];
        }
    }

    let mut out = String::new();
    let mut open_branches: Vec<usize> = Vec::new();
    let closer = if groups.is_some() {
        "</div></div>"
    } else {
        "</details></div>"
    };
    for (i, row) in rows.iter().enumerate() {
        if !shown[i] {
            continue;
        }
        while let Some(&top) = open_branches.last() {
            if Some(top) == parent[i] {
                break;
            }
            open_branches.pop();
            out.push_str(closer);
        }
        if has_children[i] {
            let row_id = claim_unique_id(format!("{TABLE_PREFIX}{token}-r{i}"), emitted_ids);
            let cells: Vec<String> = row
                .cells
                .iter()
                .map(|(n, _)| claim_unique_id(format!("{row_id}-c{n}"), emitted_ids))
                .collect();
            let labelled_by = if cells.is_empty() {
                row_id.clone()
            } else {
                cells.join(" ")
            };
            let ids = BranchIds { row: row_id, cells };
            let row_html = row.html(Some(&ids));
            match groups {
                Some(groups) => {
                    let href = (groups.toggle_href)(&group_key(i), !open[i]);
                    // The toggle's name, its label and the row's cells,
                    // differs from the row's own links; it comes first, as
                    // in the TOC, so keyboard order matches.
                    let toggle_id = claim_unique_id(format!("{}-t", ids.row), emitted_ids);
                    out.push_str(&format!(
                        "<div class=\"{TABLE_PREFIX}branch\"><a class=\"{TABLE_PREFIX}toggle\" id=\"{toggle_id}\" href=\"{}#{}\" aria-expanded=\"{}\" aria-label=\"{}\" aria-labelledby=\"{toggle_id} {labelled_by}\"></a>{row_html}",
                        attr_escape(&href),
                        ids.row,
                        open[i],
                        attr_escape(groups.toggle_label)
                    ));
                    if open[i] {
                        out.push_str(&format!("<div class=\"{TABLE_PREFIX}children\">"));
                        open_branches.push(i);
                    } else {
                        out.push_str("</div>");
                    }
                }
                None => {
                    let open = if holds_current[i] { " open" } else { "" };
                    out.push_str(&format!(
                        "<div class=\"{TABLE_PREFIX}branch\">{row_html}<details{open}><summary aria-labelledby=\"{labelled_by}\"></summary>"
                    ));
                    open_branches.push(i);
                }
            }
        } else {
            out.push_str(&row.html(None));
        }
    }
    for _ in open_branches {
        out.push_str(closer);
    }
    out
}

/// What a current entry is current as: its `aria-current` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CurrentAs {
    /// The node lies in the displayed unit.
    Page,
    /// The node opens the section the displayed unit belongs to, on an
    /// earlier unit.
    Location,
}

impl CurrentAs {
    fn aria(self) -> &'static str {
        match self {
            CurrentAs::Page => "page",
            CurrentAs::Location => "location",
        }
    }
}
