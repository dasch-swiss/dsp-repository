//! IR-backed HTML rendering — the viewer's chunk render entry point.
//!
//! Part of [`crate::viewer`], the single reusable render surface. The
//! render functions read through a [`crate::ReadHandle`], which the host
//! makes from a connection it checked out.
//!
//! Composes:
//!
//! 1. [`crate::ir::route::list_route_map_ordered`] — look up the `(root_node_id, doc_order_end)`
//!    tuple for the requested chunk. A view with no chunking has one unit, and a `file_driven` view
//!    pages its driven windows, so the cell reads the unit rather than a node.
//! 2. [`unit_range`] — intersect the picker's subtree with the chunk;
//!    [`crate::viewer::render::render_unit_range`] — stream `RenderEvent`s for that range, inside
//!    the reopened ancestor chain.
//! 3. [`crate::processing::dom_generator_ir::render_events_to_html_dedup`] — translate events to
//!    the `tei-{name} data-{attr}` HTML contract.
//!
//! The function is pure: no caching, no I/O beyond the reads of
//! `datei_store`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub use datei_store::viewer::render_chunk::*;

// Siblings within `crate::viewer`.
use super::carried_query::CarriedQuery;
use super::dt_printer::{self, RequestParams};
use super::element_images::ElementImages;
use super::highlight::{HighlightSpec, HIGHLIGHT_CLASS};
use super::render::{render_unit_range, UnitEvents};
use super::slot_render;
use super::slot_toggles::popover_id;
use super::toc_filter::TocFilter;
use crate::config::TextFromAttributeRule;
use crate::ir::error::IrError;
use crate::ir::nav_prepared::fill_unit_route;
use crate::ir::page_setup;
use crate::ir::query::{
    fetch_marker_classes_bulk, fetch_node, fetch_source_file_id, list_highlight_matches, lookup_chunk_bounds,
    nodes_in_doc_range,
};
use crate::ir::route::list_route_map_ordered;
use crate::ir::types::{
    DtTableId, NodeId, PageSetupGridItem, PageSetupSlot, RenderEvent, SlotId, SlotKind, SourceFileId, ViewId,
};
use crate::ir::view_files::{list_bindings, ViewFileKind};
use crate::ir::view_spec::ValueVariant;
use crate::prefix::{
    GRID_CELL_CLASS, GRID_CLASS, POPOVER_BODY_CLASS, POPOVER_CLASS, POPOVER_CLOSE_CLASS, POPOVER_HEAD_CLASS,
    POPOVER_LABEL_CLASS, SLOT_CLASS_PREFIX,
};
use crate::processing::dom_generator_ir::{
    attr_escape, render_events_to_html_dedup, text_escape, ElementLinkMap, EntryDecorations, MarkMap,
};
use crate::processing::dt_condition::DtConditionEnv;
use crate::processing::entry_order::order_entries;
use crate::processing::label_generator::RegexCache;
use crate::processing::references::CompiledRow;
use crate::processing::substitution::RealisationRender;
use crate::processing::text_from_attribute;
use crate::processing::whitespace::{apply_whitespace_rules, WhitespaceRules};
use crate::viewer::destinations::PagePlace;
use crate::viewer::entity_links::{EntityLinkCtx, EntityLinks, LinkSurface};
use crate::viewer::reference_links::{CellView, PageUnit, ReferenceCell, ReferenceCtx, UnitExtent};
use crate::ReadHandle;

/// Render one chunk of a view as HTML.
///
/// Returns [`IrError::NotFound`] when `chunk_idx` is out of range
/// (the `route_map` row does not exist). Other failures propagate
/// from the underlying IR calls.
///
/// The chunk is the source tree reconstructed over its range: a slot with
/// `dom_equivalent` seeds the walk with the chain of elements open at the
/// chunk's start (see [`reopened_chain`]) so chunks whose `root_node_id`
/// is not the file root still carry the structural wrappers descendant
/// CSS selectors need. The chain reaches up to the slot's picker root,
/// never above it; for a chunk rooted at the file root the wrap is a
/// no-op.
pub fn render_html_for_chunk(conn: &ReadHandle<'_>, view_id: ViewId, chunk_idx: usize) -> Result<String, IrError> {
    render_html_for_chunk_with_variants(
        conn,
        view_id,
        chunk_idx,
        &[],
        &HighlightSpec::default(),
        &RequestParams::default(),
    )
}

/// Same as [`render_html_for_chunk`], but with an explicit
/// `value_variants` list from [`crate::ir::view_spec::ViewSpec`].
/// When the list is non-empty, matching nodes get a
/// `LabelInsert` event at the start or end of the element per the
/// variant's `inject_at` — see
/// [`render_unit_range`].
///
/// The ancestor chain is also passed through the variant matcher so
/// a value-variant selector targeting `<TEI>` or `<body>` still
/// fires on the first chunk's reopened ancestors.
pub fn render_html_for_chunk_with_variants(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    chunk_idx: usize,
    value_variants: &[ValueVariant],
    highlight: &HighlightSpec,
    params: &RequestParams,
) -> Result<String, IrError> {
    render_html_for_chunk_grid(
        conn,
        view_id,
        chunk_idx,
        value_variants,
        highlight,
        params,
        None,
        &EntityLinks::default(),
    )
}

/// [`render_html_for_chunk_with_variants`] for a surface: `marks` drawn
/// into the text of its Text slots and file-driven slots (see
/// [`MarkMap`]), and the elements the view names in `links.entities`
/// linked to their register entity as the surface addresses views
/// ([`EntityLinks`]).
#[allow(clippy::too_many_arguments)]
pub fn render_html_for_chunk_with_links(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    chunk_idx: usize,
    value_variants: &[ValueVariant],
    highlight: &HighlightSpec,
    params: &RequestParams,
    marks: Option<&MarkMap>,
    links: &EntityLinks,
) -> Result<String, IrError> {
    render_html_for_chunk_grid(conn, view_id, chunk_idx, value_variants, highlight, params, marks, links)
}

/// The fragment the Configurator (dsp-incubator) preview renders for unit `chunk_idx` of
/// the view: with the view's configured `value_variants`, no marks, and entity
/// links to the preview of the register's view of project `project`; then the
/// view's image viewers, their ids carrying the unit
/// ([`crate::presenter::image_viewers::preview_viewers`]).
pub fn render_preview_fragment(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    chunk_idx: usize,
    value_variants: &[ValueVariant],
    highlight: &HighlightSpec,
    params: &RequestParams,
    project: &str,
) -> Result<String, IrError> {
    let grid = render_html_for_chunk_grid(
        conn,
        view_id,
        chunk_idx,
        value_variants,
        highlight,
        params,
        None,
        &EntityLinks::preview(project),
    )?;
    let viewers = super::iiif_image_viewer::render_image_viewers_for_chunk(
        conn,
        view_id,
        chunk_idx,
        params,
        false,
        Some(chunk_idx),
    )?;
    Ok(grid + &crate::presenter::image_viewers::preview_viewers(&viewers, chunk_idx).into_string())
}

/// The table `table_id` of the view, painted for the unit at
/// `position_idx` as a grid slot paints it, for the start-edge panel. Its
/// links carry `carried`, the page's reading state with the panel shown, so
/// a click keeps the panel. An outline's groups open and close by link:
/// `toggle_href` is the reading URL with the group `key` opened (`true`) or
/// closed, and `toggle_label` is read before a group's name on its toggle.
/// With `filter`, only the rows it keeps are painted.
#[allow(clippy::too_many_arguments)]
pub fn render_panel_table(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    table_id: DtTableId,
    position_idx: usize,
    params: &RequestParams,
    carried: &CarriedQuery,
    links: &EntityLinks,
    toggle_href: &dyn Fn(&str, bool) -> String,
    toggle_label: &str,
    filter: Option<&TocFilter>,
) -> Result<PanelTable, IrError> {
    let position = resolve_position(conn, view_id, position_idx)?;
    let carried_suffix = carried.to_query_suffix();
    let surface = LinkSurface::new(links, view_id, &carried_suffix);
    let link_ctx = match &surface {
        Some(surface) => EntityLinkCtx::build(conn, surface)?,
        None => None,
    };
    let mut emitted_ids = HashSet::new();
    let mut ctx = dt_printer::DtRenderCtx {
        view_id,
        chunk_root: match position {
            CellPosition::Chunk(root) => Some(root),
            CellPosition::Whole | CellPosition::Unit(_) => None,
        },
        params: params.clone(),
        emitted_ids: &mut emitted_ids,
        marks: None,
        links: link_ctx.as_ref(),
        references: None,
        position: position_idx,
        carried_suffix: &carried_suffix,
    };
    let groups = dt_printer::PanelGroups::new(carried.groups(), toggle_href, toggle_label, filter);
    let html = if links.reads_prepared_navigation() {
        dt_printer::render_panel_table_cell_prepared(conn, table_id, &mut ctx, &groups)?
    } else {
        dt_printer::render_panel_table_cell(conn, table_id, &mut ctx, &groups)?
    };
    let html = fill_unit_route(html, links.unit_route());
    Ok(PanelTable { html, matched: groups.matched() })
}

/// A table painted for the panel ([`render_panel_table`]).
pub struct PanelTable {
    pub html: String,
    /// Whether it shows a row: always without a filter, else when the
    /// filter kept one.
    pub matched: bool,
}

/// Where a grid cell reads from — the view's reading position.
///
/// A view that chunks pages chunks, and every cell resolves against the
/// chunk's root node. A `file_based` view with no chunking has one unit,
/// the whole view: a table keeps its own scope and a text slot searches
/// every bound file. The other kinds page units spanning every file:
/// there is no single node to hand a cell, so the position is the unit's
/// place in the operator's order and the slot resolves what it needs
/// from the derived tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellPosition {
    Chunk(NodeId),
    Whole,
    Unit(usize),
}

/// The cell position of display-order index `position_idx`, resolved
/// against the view's configured order.
fn resolve_position(conn: &ReadHandle<'_>, view_id: ViewId, position_idx: usize) -> Result<CellPosition, IrError> {
    use crate::ir::view_config::{resolve_unit_model, UnitModel};
    Ok(match resolve_unit_model(conn, view_id)? {
        UnitModel::Chunks => {
            let chunks = list_route_map_ordered(conn, view_id)?;
            let chunk = chunks
                .get(position_idx)
                .ok_or_else(|| IrError::not_found(format!("chunk {position_idx}")))?;
            CellPosition::Chunk(chunk.root_node_id)
        }
        UnitModel::Whole => {
            if position_idx != 0 {
                return Err(IrError::not_found(format!("unit {position_idx}")));
            }
            CellPosition::Whole
        }
        UnitModel::DrivenWindows => {
            // The position in the driving file's declared order.
            let units = crate::ir::driven_grid_read::list_driven_windows_ordered(conn, view_id)?;
            if position_idx >= units.len() {
                return Err(IrError::not_found(format!("unit {position_idx}")));
            }
            CellPosition::Unit(position_idx)
        }
    })
}

/// Page-setup grid render path.
///
/// Iterates `list_grid_items` (which is already `ORDER BY row_index,
/// col_start` — row-major). For each item:
///
/// - **Empty cell** (`slot_id = None`): emit `<div class="datei-grid-cell
///   datei-grid-cell-r{row}-c{col}" style="…"></div>`.
/// - **Bound to a slot**:
///   1. Resolve the slot's picker root (chunk-bounded by default; view-scope when
///      `slot.ignore_chunk_boundaries`).
///   2. Apply the ref-keep flags — narrows the subtree when either flag is set.
///   3. Build the event stream: `dom_equivalent=true` reopens the full ancestor chain around the
///      picker root's subtree; `dom_equivalent=false` renders only the bare picker subtree.
///   4. Stamp `[datei-slot-{token}]` on the cell's rendered elements (from the event `Open`s, in
///      `text_cell_events`). `datei-grid` goes on the wrapper `<div>` only: on a descendant,
///      `.datei-grid { display: grid; … }` would make it a nested grid.
///   5. Emit `render_events_to_html_dedup` with **this slot's map alone** — never merged across
///      slots. Entity links and reference links merge into one per-element link map in
///      [`finish_cell`]; a reference link replaces an entity link on the same element.
///
/// When the view declares reference rows, every text cell is read first
/// ([`read_text_cells`], hidden cells included) and the page's entry
/// numbers and back-links are derived from them; each cell then renders
/// from its pre-read events instead of reading again, asking the reference
/// context for its links.
///
/// Each cell is wrapped in a `<div class="datei-grid-cell
/// datei-grid-cell-r{row}-c{col}" style="…">` emitted by this function —
/// [`render_grid_cell_body`] returns the cell's contents only, so the
/// geometry has one writer. The concatenation is wrapped in a
/// `<div class="datei-grid">`.
#[allow(clippy::too_many_arguments)]
fn render_html_for_chunk_grid(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    // A position in the view's display order: a chunk index on a
    // `file_based` view, a unit index on any other kind.
    position_idx: usize,
    value_variants: &[ValueVariant],
    highlight: &HighlightSpec,
    params: &RequestParams,
    marks: Option<&MarkMap>,
    links: &EntityLinks,
) -> Result<String, IrError> {
    // A view's page setup is seeded when the view is created, so the row
    // is always there; a read that finds nothing means the DB is corrupt.
    if page_setup::get_grid(conn, view_id)?.is_none() {
        return Err(IrError::Invariant(
            "view is missing its page setup; delete the project DB and reload",
        ));
    }

    // Resolve the requested position against the view's configured
    // display order ONCE, here, so the body, milestone stamping and
    // slot resolution cannot disagree about what is being rendered.
    // Which order that is depends on the view's kind: a `file_based`
    // view pages chunks and every cell keys off the resolved
    // `root_node_id`, its stable identity; the other kinds page units
    // and the cell gets the unit itself.
    let position = resolve_position(conn, view_id, position_idx)?;

    let items = page_setup::list_grid_items(conn, view_id)?;
    let slots = page_setup::list_slots(conn, view_id)?;
    let carried = CarriedQuery::for_view(conn, view_id, &params.0)?;
    let carried_suffix = carried.to_query_suffix();
    let whitespace = crate::ir::view_config::resolve_whitespace_rules(conn, view_id)?;
    let text_from_attribute = crate::ir::view_config::resolve_text_from_attribute(conn, view_id)?;
    let element_images = ElementImages::read(conn, view_id)?;
    let surface = LinkSurface::new(links, view_id, &carried_suffix);
    let link_ctx = match &surface {
        Some(surface) => EntityLinkCtx::build(conn, surface)?,
        None => None,
    };
    let hidden = carried.hidden_slots();

    // With reference rows, every text cell of the page is read first —
    // hidden ones included — because a reference's number depends on the
    // entries held by cells that may not render.
    let reference_rows = crate::ir::view_config::resolve_reference_rows(conn, view_id)?;
    let (mut text_cells, references) = if reference_rows.is_empty() {
        (HashMap::new(), None)
    } else {
        // A slot renders when the grid places any item bound to it.
        let rendered_slots: HashSet<SlotId> = items
            .iter()
            .filter(|item| placed_in_grid(item, &slots, &carried))
            .filter_map(|item| item.slot_id)
            .collect();
        let here = PagePlace {
            view_label: crate::ir::db::view_label_in_conn(conn, view_id)?,
            unit_label: match position {
                CellPosition::Chunk(root) => crate::ir::chunk_labels::stored_label(conn, view_id, root)?,
                CellPosition::Whole | CellPosition::Unit(_) => None,
            },
            position: position_idx,
        };
        let (cells, ctx) = read_text_cells(
            conn,
            view_id,
            position,
            here,
            value_variants,
            highlight,
            &items,
            &slots,
            &reference_rows,
            surface.as_ref(),
            &rendered_slots,
            params,
        )?;
        (cells, Some(ctx))
    };

    let cell_ctx = CellRenderCtx {
        conn,
        view_id,
        position,
        position_idx,
        value_variants,
        whitespace: &whitespace,
        text_from_attribute: &text_from_attribute,
        realisation: carried.realisation(),
        element_images: &element_images,
        slots: &slots,
        highlight,
        params,
        marks,
        links: link_ctx.as_ref(),
        references: references.as_ref(),
        carried_suffix: &carried_suffix,
        prepared_navigation: links.reads_prepared_navigation(),
    };

    let mut out = String::new();
    if hidden.is_empty() {
        out.push_str(&format!("<div class=\"{GRID_CLASS}\">"));
    } else {
        out.push_str(&format!(
            "<div class=\"{GRID_CLASS}\" data-hidden-slots=\"{}\">",
            attr_escape(&hidden.to_attribute_value())
        ));
    }
    // One `id`-uniqueness set for the whole page; each cell is a separate
    // emit call.
    let mut emitted_ids = HashSet::new();
    let visible: Vec<_> = items.iter().filter(|item| placed_in_grid(item, &slots, &carried)).collect();
    let mut bindings_left: HashMap<SlotId, usize> = HashMap::new();
    for slot_id in visible.iter().filter_map(|item| item.slot_id) {
        *bindings_left.entry(slot_id).or_default() += 1;
    }
    for item in visible {
        // Geometry here, content below: the cell's row, column and span
        // come from `item` alone and never from the reading position.
        let r_line = item.row_index + 1;
        let c_line = item.col_start + 1;
        let span = item.col_span;
        let row = if item.row_span > 1 {
            format!("{r_line} / span {}", item.row_span)
        } else {
            r_line.to_string()
        };
        out.push_str(&format!(
            "<div class=\"{cell} {cell}-r{r_line}-c{c_line}\" \
             style=\"grid-row: {row}; grid-column: {c_line} / span {span}\">",
            cell = GRID_CELL_CLASS,
        ));
        // The slot's last visible item takes its pre-read cell; earlier
        // ones render a copy.
        let last_binding = item.slot_id.is_some_and(|id| {
            let left = bindings_left.entry(id).or_default();
            *left -= 1;
            *left == 0
        });
        out.push_str(&render_grid_cell_body(
            &cell_ctx,
            item.slot_id,
            &mut text_cells,
            last_binding,
            &mut emitted_ids,
        )?);
        out.push_str("</div>");
    }
    out.push_str("</div>");
    // Each popover slot once, outside the grid, in the order the view lists them.
    for name in carried.popover_slots() {
        let Some(slot) = slots.iter().find(|s| &s.name == name) else {
            continue;
        };
        if !shown_in_popover(slot, &items, &carried) {
            continue;
        }
        let id = attr_escape(&popover_id(name));
        let label = slot_label(&carried, name);
        out.push_str(&format!(
            "<div popover id=\"{id}\" class=\"{POPOVER_CLASS}\" role=\"dialog\" aria-labelledby=\"{id}-label\">\
             <div class=\"{POPOVER_HEAD_CLASS}\">\
             <span class=\"{POPOVER_LABEL_CLASS}\" id=\"{id}-label\">{}</span>",
            text_escape(label)
        ));
        out.push_str(&format!(
            "<button type=\"button\" class=\"{POPOVER_CLOSE_CLASS}\" popovertarget=\"{id}\" \
             popovertargetaction=\"hide\" aria-label=\"Close\"><span aria-hidden=\"true\">\u{d7}</span></button></div>\
             <div class=\"{POPOVER_BODY_CLASS}\">"
        ));
        out.push_str(&render_grid_cell_body(
            &cell_ctx,
            Some(slot.id),
            &mut text_cells,
            true,
            &mut emitted_ids,
        )?);
        out.push_str("</div></div>");
    }
    Ok(fill_unit_route(out, links.unit_route()))
}

/// The name a reader knows the slot `name` by: its toggle's label when it
/// is hideable, else its name.
fn slot_label<'a>(carried: &'a CarriedQuery, name: &'a str) -> &'a str {
    carried
        .hideable_slots()
        .iter()
        .find(|hideable| hideable.name == name)
        .map_or(name, |hideable| hideable.label.as_str())
}

/// What every cell of one page render reads: the connection, the reading
/// position, the view's rules and the page's carried state. Per-cell values
/// (the slot, the pre-read cells, the emitted ids) stay arguments.
struct CellRenderCtx<'a> {
    conn: &'a ReadHandle<'a>,
    view_id: ViewId,
    position: CellPosition,
    position_idx: usize,
    value_variants: &'a [ValueVariant],
    whitespace: &'a WhitespaceRules,
    text_from_attribute: &'a [TextFromAttributeRule],
    realisation: &'a RealisationRender,
    element_images: &'a ElementImages,
    slots: &'a [PageSetupSlot],
    highlight: &'a HighlightSpec,
    params: &'a RequestParams,
    marks: Option<&'a MarkMap>,
    links: Option<&'a EntityLinkCtx<'a>>,
    references: Option<&'a ReferenceCtx<'a>>,
    carried_suffix: &'a str,
    prepared_navigation: bool,
}

/// Returns the contents of one grid cell; the positioned wrapper is
/// the caller's. A text slot's cell comes from `text_cells` when the page
/// pre-read it — moved out when `last_binding`, else copied — and is read
/// here otherwise.
fn render_grid_cell_body(
    cx: &CellRenderCtx<'_>,
    slot_id: Option<SlotId>,
    text_cells: &mut HashMap<SlotId, Option<CellEvents>>,
    last_binding: bool,
    emitted_ids: &mut HashSet<String>,
) -> Result<String, IrError> {
    let &CellRenderCtx {
        conn,
        view_id,
        position,
        position_idx,
        value_variants,
        slots,
        highlight,
        params,
        marks,
        links,
        references,
        carried_suffix,
        prepared_navigation,
        ..
    } = cx;
    // Empty grid item — no bound slot.
    let Some(slot_id) = slot_id else {
        return Ok(String::new());
    };
    let Some(slot) = slots.iter().find(|s| s.id == slot_id) else {
        // Dangling slot_id (shouldn't happen — the FK is enforced —
        // but treat as empty cell rather than error).
        return Ok(String::new());
    };

    match slot.kind {
        // A file-driven slot paints the window the driving file declared at
        // this position. The grid is the artefact's, so the slot carries
        // no picker and no table — only the row design decides how a cell
        // is painted, and until one is configured every column paints its
        // node.
        SlotKind::FileDriven => {
            let CellPosition::Unit(position_idx) = position else {
                // A file-driven slot only fits a `file_driven` view, which
                // pages units — the kind gate in `create_slot` makes the
                // chunk case unconstructible.
                return Ok(String::new());
            };
            // The saved design if the view has one, the default
            // otherwise. `None` means never designed — not designed as
            // empty, which is a grid that deliberately paints nothing.
            let def = crate::ir::driven_grid::definition_or_default(conn, view_id)?;
            let mut ctx = dt_printer::DtRenderCtx {
                view_id,
                chunk_root: None,
                params: params.clone(),
                emitted_ids,
                marks,
                links,
                references,
                position: position_idx,
                carried_suffix,
            };
            crate::viewer::driven_printer::render_driven_grid(conn, &def, position_idx, &mut ctx)
        }
        // A Table slot paints through the DaTEI Table printer instead of
        // the picker path: it resolves its own scope from the table's
        // definition and emits only what its rules match. A slot whose
        // table was deleted (`dt_table_id` NULL via SET NULL) renders an
        // empty cell. It is the one kind that fits either position — a
        // chunk narrows its scope, a unit leaves it at the table's own.
        SlotKind::Table => {
            let Some(table_id) = slot.dt_table_id else {
                return Ok(String::new());
            };
            let mut ctx = dt_printer::DtRenderCtx {
                view_id,
                chunk_root: match position {
                    CellPosition::Chunk(root) => Some(root),
                    CellPosition::Whole | CellPosition::Unit(_) => None,
                },
                params: params.clone(),
                emitted_ids,
                marks: None,
                links,
                references,
                position: position_idx,
                carried_suffix,
            };
            if prepared_navigation {
                dt_printer::render_table_cell_prepared(conn, table_id, &mut ctx)
            } else {
                dt_printer::render_table_cell(conn, table_id, &mut ctx)
            }
        }
        SlotKind::Text => {
            let pre_read = if last_binding {
                text_cells.remove(&slot.id)
            } else {
                text_cells.get(&slot.id).cloned()
            };
            let cell = match pre_read {
                Some(read) => read,
                None => {
                    text_cell_events(conn, view_id, position, value_variants, slot, highlight, &mut RegexCache::new())?
                }
            };
            let Some(cell) = cell else {
                return Ok(String::new());
            };
            finish_cell(cx, cell, slot, emitted_ids)
        }
    }
}

/// Whether the screen shows `slot` in a popover: the view names it a
/// popover slot and the grid binds it.
fn shown_in_popover(slot: &PageSetupSlot, items: &[PageSetupGridItem], carried: &CarriedQuery) -> bool {
    carried.is_popover_slot(&slot.name) && items.iter().any(|item| item.slot_id == Some(slot.id))
}

/// Whether the grid places `item`. A hideable item bound to a hidden slot is
/// not rendered; its neighbours keep the placement they have. A popover
/// slot's items are not placed; its content follows the grid.
fn placed_in_grid(item: &PageSetupGridItem, slots: &[PageSetupSlot], carried: &CarriedQuery) -> bool {
    let slot_name = item
        .slot_id
        .and_then(|id| slots.iter().find(|s| s.id == id))
        .map(|s| s.name.as_str());
    if slot_name.is_some_and(|name| carried.is_popover_slot(name)) {
        return false;
    }
    !(item.hideable && slot_name.is_some_and(|name| carried.hidden_slots().contains(name)))
}

/// Every text cell of the page, by slot, in cell order, and the page's
/// reference context built from them, the page placed at `here`. Cells of
/// footnote slots hold the entries; the other text cells hold the
/// references that number them, each marked rendered when its slot is in
/// `rendered_slots`. The rows' conditions read `params`.
#[allow(clippy::too_many_arguments)]
fn read_text_cells<'a>(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    position: CellPosition,
    here: PagePlace,
    value_variants: &[ValueVariant],
    highlight: &HighlightSpec,
    items: &[PageSetupGridItem],
    slots: &[PageSetupSlot],
    reference_rows: &'a [CompiledRow],
    surface: Option<&'a LinkSurface>,
    rendered_slots: &HashSet<SlotId>,
    params: &RequestParams,
) -> Result<(HashMap<SlotId, Option<CellEvents>>, ReferenceCtx<'a>), IrError> {
    let mut cells = HashMap::new();
    let mut regex_cache = RegexCache::new();
    let mut in_cell_order: Vec<&PageSetupSlot> = Vec::new();
    for slot in items
        .iter()
        .filter_map(|item| slots.iter().find(|s| Some(s.id) == item.slot_id))
        .filter(|s| s.kind == SlotKind::Text)
    {
        if cells.contains_key(&slot.id) {
            continue;
        }
        let cell = text_cell_events(conn, view_id, position, value_variants, slot, highlight, &mut regex_cache)?;
        cells.insert(slot.id, cell);
        in_cell_order.push(slot);
    }
    let references = {
        let mut footnote_cells: Vec<CellView<'_>> = Vec::new();
        let mut reference_cells: Vec<ReferenceCell<'_>> = Vec::new();
        for slot in in_cell_order {
            let Some(Some(cell)) = cells.get(&slot.id) else {
                continue;
            };
            let view = (cell.events.as_slice(), &cell.load_markers);
            if slot.is_footnote_slot() {
                footnote_cells.push(view);
            } else {
                reference_cells.push(ReferenceCell { cell: view, rendered: rendered_slots.contains(&slot.id) });
            }
        }
        let conditioned = reference_rows.iter().any(|r| r.condition.is_some());
        let env = DtConditionEnv {
            chunk_index: match position {
                CellPosition::Chunk(_) => Some(here.position as i64),
                CellPosition::Whole | CellPosition::Unit(_) => None,
            },
            file_name: match position {
                CellPosition::Chunk(root) if conditioned => Some(crate::viewer::table_reads::file_name_of(conn, root)?),
                CellPosition::Chunk(_) | CellPosition::Whole | CellPosition::Unit(_) => None,
            },
            params: Arc::clone(&params.0),
        };
        let extent = match position {
            CellPosition::Chunk(root) => {
                let (_, end, file, start) = lookup_chunk_bounds(conn, view_id, root)?
                    .ok_or(IrError::Invariant("a chunk without its route_map row"))?;
                UnitExtent::Chunk { file: SourceFileId(file), start, end }
            }
            CellPosition::Whole => UnitExtent::Files(
                list_bindings(conn, view_id)?
                    .into_iter()
                    .filter(|b| b.kind == ViewFileKind::Tei)
                    .map(|b| b.source_file_id)
                    .collect(),
            ),
            // A driven unit has no text cells, so no entry to link back to.
            CellPosition::Unit(_) => UnitExtent::Files(HashSet::new()),
        };
        ReferenceCtx::build(
            conn,
            reference_rows,
            surface,
            PageUnit { here, extent, env },
            &footnote_cells,
            &reference_cells,
        )?
    };
    Ok((cells, references))
}

/// A text cell's event stream and marker maps, before the whitespace pass
/// and serialisation.
#[derive(Clone)]
struct CellEvents {
    events: Vec<RenderEvent>,
    load_markers: HashMap<NodeId, Vec<String>>,
    slot_markers: HashMap<NodeId, Vec<String>>,
    /// The entries a footnote slot's ref filter matched; `None` without one.
    matched: Option<HashSet<NodeId>>,
    /// The elements opened before the cell's own range: the reopened chain
    /// and the milestones carried in.
    reopened: HashSet<NodeId>,
}

/// The events of a `Text` slot's cell, `None` when the cell is empty.
fn text_cell_events(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    position: CellPosition,
    value_variants: &[ValueVariant],
    slot: &PageSetupSlot,
    highlight: &HighlightSpec,
    regex_cache: &mut RegexCache,
) -> Result<Option<CellEvents>, IrError> {
    // From here the slot is `Text`. It reads a chunk, or the whole view
    // of a `file_based` view with no chunking.
    let chunk_root = match position {
        CellPosition::Chunk(root) => Some(root),
        CellPosition::Whole => None,
        // Unconstructible for the same reason, in the other direction.
        CellPosition::Unit(_) => return Ok(None),
    };

    // Resolve the picker root. `None` → empty cell. Without a chunk the
    // search spans every bound file, whatever the slot's stored
    // `ignore_chunk_boundaries`.
    let Some(picker_root) = slot_render::resolve_slot_root(conn, slot, view_id, chunk_root)? else {
        return Ok(None);
    };

    // Compute the allowed set from ref filters (None = no filter). The
    // keep-only filters link from a chunk; without one they do not apply.
    let (allowed, matched) = match chunk_root {
        Some(chunk_root) => match slot_render::apply_ref_filters(conn, slot, picker_root, view_id, chunk_root)? {
            Some(filter) => (Some(filter.allowed), Some(filter.matched)),
            None => (None, None),
        },
        None => (None, None),
    };

    // Detect the "wrapping-picker" case: the slot respects chunk
    // boundaries (`ignore_chunk_boundaries=false`) and the resolved
    // picker is a wrapper overlapping the chunk (e.g.
    // picker_element="TEI" or "body" with chunks split at <pb>). Two
    // sub-shapes both need clamping to the intersection of the picker's
    // subtree and the chunk:
    //
    //   (a) STRICT ANCESTOR — picker.doc_order < chunk_root.doc_order
    //       and picker.subtree_end reaches into the chunk. Reached when
    //       chunk_root is a milestone deep in the tree (e.g. chunk 1
    //       rooted at <pb>). Clamp the body to `min(picker.subtree_end,
    //       chunk_doc_end)` and reopen the ancestor chain from picker
    //       downwards. When the picker covers only part of the chunk
    //       (e.g. <body> for a final chunk that runs past </body> into
    //       <back>), the clamp stops at </body>.
    //
    //   (b) SAME ROOT AS FILE ROOT — picker.doc_order ==
    //       chunk_root.doc_order and picker.subtree_end > chunk_doc_end.
    //       Reached when chunk_root IS the file root (e.g. chunk 0
    //       preamble of a milestone split — root=<TEI>, doc_end just
    //       before the first <pb>). Clamp the body to chunk_doc_end so
    //       we don't render the sibling chunks' content. No extra
    //       ancestor chain to reopen.
    //
    // Without this clamp we would render `[picker..picker.subtree_end]`
    // which for picker=<TEI> is the whole file — every chunk cell
    // would leak every sibling chunk's body.
    let picker_node = fetch_node(conn, picker_root)?;

    // Chunk-bounded render range: the intersection of the picker's
    // subtree and the chunk. `ignore_chunk_boundaries` renders the whole
    // picker subtree instead (handled by the `None` arm below).
    let reopen = if slot.dom_equivalent {
        Reopen::AboveScope
    } else {
        Reopen::None
    };
    let range: UnitRange = match chunk_root.filter(|_| !slot.ignore_chunk_boundaries) {
        None => UnitRange {
            chain: match reopen {
                Reopen::None => Vec::new(),
                Reopen::FromScope | Reopen::AboveScope => reopened_chain(conn, picker_root, None)?,
            },
            range_start: picker_root,
            range_end: picker_node.subtree_end,
        },
        Some(chunk_root) => match lookup_chunk_bounds(conn, view_id, chunk_root)? {
            Some((_root, chunk_doc_end, chunk_sf, _chunk_root_doc_order)) => {
                let picker_sf = fetch_source_file_id(conn, picker_root)?;
                // A chunk-bounded slot never reaches outside the chunk's
                // file; a cross-file picker renders nothing here.
                if picker_sf != chunk_sf {
                    return Ok(None);
                }
                // Picker and chunk disjoint — empty cell.
                let Some(range) = unit_range(conn, chunk_root, chunk_doc_end, picker_root, reopen)? else {
                    return Ok(None);
                };
                range
            }
            // No route_map row for this chunk — render nothing rather
            // than leak the whole picker subtree.
            None => return Ok(None),
        },
    };
    let UnitRange { chain, range_start: body_root, range_end: body_end } = range;
    let UnitEvents { mut events, body_start, present } =
        render_unit_range(conn, &chain, body_root, body_end, value_variants, regex_cache, allowed.as_ref())?;
    if !present {
        return Ok(None);
    }

    // Milestone propagation: stamp `data-ms-{kind}-{attr}` onto every
    // element following a milestone (incl. carry-in onto the reopened
    // ancestor chain), and splice any carry-in elements at the body top.
    //
    // The carry-in seed is taken where the rendered text starts: the
    // chunk root, or — with no chunk — the rendered node itself.
    //
    // `body_end` is the `doc_order` of the last node the events came
    // from, so every milestone the walk passes lies inside the range the
    // stamping reads. With no chunk, or a slot that ignores the chunk
    // boundaries, the events start at the picker, not at the chunk root.
    let mut body_from = body_start;
    let stamp_start = match chunk_root {
        Some(chunk_root) => lookup_chunk_bounds(conn, view_id, chunk_root)?
            .map(|(_root, _end, sf, start)| (crate::ir::SourceFileId(sf), start)),
        None => Some((
            crate::ir::SourceFileId(fetch_source_file_id(conn, picker_root)?),
            picker_node.doc_order,
        )),
    };
    if let Some((sf, start)) = stamp_start {
        let rendered_from = if chunk_root.is_some() && !slot.ignore_chunk_boundaries {
            start
        } else {
            picker_node.doc_order
        };
        let carry_events = super::milestone_stamp::stamp_and_carry_in(
            conn,
            view_id,
            sf,
            start,
            rendered_from..=body_end,
            &mut events,
        )?;
        if !carry_events.is_empty() {
            body_from += carry_events.len();
            events.splice(body_start..body_start, carry_events);
        }
    }
    let reopened: HashSet<NodeId> = events[..body_from]
        .iter()
        .filter_map(|ev| match ev {
            RenderEvent::Open { node_id, .. } => Some(*node_id),
            _ => None,
        })
        .collect();

    // Load markers for every element in the event stream. Distinct ids:
    // the bulk queries chunk their `IN (...)` lists, so a repeated id
    // could come back from two batches.
    let mut seen_ids: HashSet<NodeId> = HashSet::new();
    let element_ids: Vec<NodeId> = events
        .iter()
        .filter_map(|ev| match ev {
            RenderEvent::Open { node_id, .. } => Some(*node_id),
            _ => None,
        })
        .filter(|id| seen_ids.insert(*id))
        .collect();
    let load_markers = fetch_marker_classes_bulk(conn, &element_ids)?;

    // Slot and highlight classes, stamped from the cell's own `Open`s
    // (carried-in elements and the reopened chain included). Both go
    // through `add_class`: an insert-if-vacant merge would drop one of a
    // node's two classes.
    //
    // Without `dom_equivalent` only an `Open` inside the picker subtree
    // carries the slot class; the chain above the picker and a carried-in
    // element outside it carry none. `RenderEvent::Open` has no
    // `doc_order`, so that membership is one bulk read. Highlights are
    // likewise limited to the picker subtree.
    let highlight_on = highlight.highlight && highlight.has_criterion();
    let in_picker: HashSet<NodeId> = if slot.dom_equivalent && !highlight_on {
        HashSet::new()
    } else {
        nodes_in_doc_range(
            conn,
            &element_ids,
            fetch_source_file_id(conn, picker_root)?,
            picker_node.doc_order,
            picker_node.subtree_end,
        )?
    };
    let slot_marker = format!("{SLOT_CLASS_PREFIX}{}", slot.name);
    let mut slot_markers: HashMap<NodeId, Vec<String>> = HashMap::new();
    for node_id in &element_ids {
        if slot.dom_equivalent || in_picker.contains(node_id) {
            add_class(&mut slot_markers, *node_id, &slot_marker);
        }
    }

    // Guarded so the no-highlight path costs nothing at all.
    if highlight_on {
        let candidates: Vec<NodeId> = element_ids.iter().copied().filter(|id| in_picker.contains(id)).collect();
        let matches = list_highlight_matches(
            conn,
            &candidates,
            highlight.elem.as_deref(),
            highlight.attr.as_deref(),
            highlight.attr_value.as_deref(),
        )?;
        for node_id in matches {
            add_class(&mut slot_markers, node_id, HIGHLIGHT_CLASS);
        }
    }

    Ok(Some(CellEvents { events, load_markers, slot_markers, matched, reopened }))
}

/// Append `class` to the node's class list unless already present.
/// A node can head more than one `Open`; a blind push would emit the
/// class twice on one element
/// (`no_marker_class_is_emitted_twice_on_one_element`).
fn add_class(map: &mut HashMap<NodeId, Vec<String>>, node_id: NodeId, class: &str) {
    let classes = map.entry(node_id).or_default();
    if !classes.iter().any(|c| c == class) {
        classes.push(class.to_string());
    }
}

fn finish_cell(
    cx: &CellRenderCtx<'_>,
    cell: CellEvents,
    slot: &PageSetupSlot,
    emitted_ids: &mut HashSet<String>,
) -> Result<String, IrError> {
    let &CellRenderCtx {
        conn,
        whitespace,
        text_from_attribute,
        realisation,
        element_images,
        marks,
        links,
        references,
        ..
    } = cx;
    let CellEvents { events, load_markers, slot_markers, matched, reopened } = cell;
    // With the view's reference rows (`references`) entries link back in
    // every text cell; `matched` is set only for a footnote slot, whose
    // entries are also numbered and ordered.
    let no_numbers = HashMap::new();
    let (events, entries) = match references {
        Some(references) => {
            let (events, numbers) = match &matched {
                Some(matched) => (
                    order_entries(
                        events,
                        matched,
                        &references.entry_numbers,
                        &references.reach,
                        slot.unreached_entries,
                    ),
                    &references.entry_numbers,
                ),
                None => (events, &no_numbers),
            };
            let decorations = EntryDecorations { numbers, back_links: &references.back_links };
            (events, Some(decorations))
        }
        None => (events, None),
    };
    let (events, mut emptied) = text_from_attribute::apply(events, text_from_attribute);
    let (events, substituted_empty) = realisation.apply(events);
    emptied.extend(substituted_empty);
    let events = apply_whitespace_rules(events, whitespace, &load_markers, &emptied);
    // After the whitespace and text rules: a group prints no text and takes no part in them.
    let events = element_images.insert(conn, events, &reopened)?;
    let link_map = cell_link_map(conn, links, references, &events, &load_markers)?;
    let cell_body = render_events_to_html_dedup(
        &events,
        &load_markers,
        Some(&slot_markers),
        marks,
        link_map.as_ref(),
        entries,
        emitted_ids,
    );
    Ok(cell_body)
}

/// The entity and reference links of the elements among `events`' opens;
/// `markers` are their load markers. A reference link replaces an entity
/// link on the same element.
pub(crate) fn cell_link_map(
    conn: &ReadHandle<'_>,
    links: Option<&EntityLinkCtx<'_>>,
    references: Option<&ReferenceCtx<'_>>,
    events: &[RenderEvent],
    markers: &HashMap<NodeId, Vec<String>>,
) -> Result<Option<ElementLinkMap>, IrError> {
    let mut link_map = match links {
        Some(links) => Some(links.link_map(conn, events)?),
        None => None,
    };
    if let Some(references) = references {
        link_map
            .get_or_insert_with(HashMap::new)
            .extend(references.link_map(conn, events, markers)?);
    }
    Ok(link_map)
}

#[cfg(test)]
mod tests {
    use datei_store_build::ir::db::IrDbWrites;
    use datei_store_build::ir::lifecycle::IrDbLifecycle;
    use datei_store_build::ir::load::IrDbLoad;
    use datei_store_build::ir::page_setup;
    use datei_store_build::ir::route::IrDbRoute;
    use tempfile::NamedTempFile;

    use super::*;
    use crate::ir::db::IrDb;
    use crate::ir::types::SlotKind;

    const FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p xml:id="p1">hello</p>
<p xml:id="p2">world</p>
</body></text></TEI>"#;

    fn seed_db() -> (NamedTempFile, IrDb, ViewId) {
        let tmp = NamedTempFile::new().unwrap();
        let path = tmp.path().to_path_buf();
        let mut db = IrDb::open(&path).unwrap();
        let sf = db
            .register_source_file(
                &crate::files::LogicalPath::new("f.xml").unwrap(),
                "f.xml",
                crate::ir::view_files::ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf, FIXTURE, &crate::odd::conflict::ConflictMap::default())
            .unwrap();
        let view = db.ensure_view("v").unwrap();
        // Bind the TEI file to the view so the router can discover it
        // via view_files; the default `GranularityConfig` (`PerFile`)
        // produces one chunk per source file.
        db.bind_view_file(view, sf, crate::ir::view_files::ViewFileKind::Tei, 0)
            .unwrap();
        db.rebuild_route_map(view).unwrap();
        // Reader path uses list_route_map_ordered which joins
        // chunk_orders — populate Layer B with an identity mapping
        // so the readers can find each chunk.
        db.materialise_layer_b_identity(view).unwrap();
        // Every view carries a page setup; the render path requires it.
        // Bind a text slot picking `<text>` to the grid item so the cell
        // paints the document body.
        db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
            page_setup::seed_default(tx.conn(), view)?;
            let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
            let slot = page_setup::create_slot(
                tx.conn(),
                view,
                "main",
                SlotKind::Text,
                page_setup::SlotFlags::default(),
                "text",
                None,
            )?;
            page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
            Ok(())
        })
        .unwrap();
        (tmp, db, view)
    }

    #[test]
    fn returns_non_empty_html_for_chunk_zero() {
        let (_tmp, db, view) = seed_db();
        let html = render_html_for_chunk(&ReadHandle::new(db.conn()), view, 0).expect("render chunk 0");
        assert!(!html.is_empty(), "rendered HTML must be non-empty");
        assert!(html.contains("<tei-tei"), "expected tei-tei root: {html}");
        assert!(html.contains("hello"));
        assert!(html.contains("world"));
    }

    #[test]
    fn out_of_range_chunk_returns_not_found() {
        let (_tmp, db, view) = seed_db();
        let err = render_html_for_chunk(&ReadHandle::new(db.conn()), view, 999).expect_err("must error");
        match err {
            IrError::NotFound(msg) => assert!(msg.contains("chunk 999"), "got: {msg}"),
            other => panic!("expected NotFound, got {other:?}"),
        }
    }
}
