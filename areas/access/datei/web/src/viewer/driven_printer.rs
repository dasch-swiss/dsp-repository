//! The driven-grid printer — paints one window of a `file_driven`
//! view.
//!
//! # What it paints
//!
//! One window is a grid: the window's columns across, the driving
//! file's declared alignments down. Which columns a window has is the
//! column axis setting's call. Every alignment paints once, and every
//! window column gets a cell — under the union axis that includes a
//! column this window does not declare, which paints empty rather than
//! shifting the ones after it. An alignment that names one node (a `<ptr>`
//! assembling a header) therefore paints one filled cell and the rest
//! empty; no layout mode is involved.
//!
//! That "every window column, always" rule is what separates this from
//! the sequential table printer. There, a cell whose guard fails emits
//! nothing and the cells after it move up; here the window's columns are
//! shared by every alignment of the window, so a hole has to stay a
//! hole or the grid stops lining up. A cell's guard therefore
//! decides its *content*, never its presence.
//!
//! # Firing
//!
//! There is no discovery and no matching: the driving file already
//! said which nodes to assemble, so an alignment fires once,
//! unconditionally, and the band's guard only decides whether it
//! paints. Ordering is the artefact's — `window_idx`, then
//! `alignment_idx`, then the band definition's own order.
//!
//! # Emission
//!
//! Column-major: one `datei-driven-col` per window column, holding that
//! column's cells in alignment order, each cell carrying its band's
//! `datei-driven-band-{token}` class and its alignment's `data-alignment`.
//! A column is therefore one contiguous run, so whether the columns
//! line up band by band or flow independently is the stylesheet's
//! choice, not the markup's: the seeded layout
//! ([`crate::ir::edited_css_seed::seed_file_driven_layout_rows`])
//! lines them up, and `.datei-driven-col { display: block; }` lets each
//! flow on its own. Every column is painted and every column gets a
//! heading; the markup that states `?hide=` (`hidden`, `--datei-driven-col`,
//! `--datei-driven-columns`) is specified in `docs/src/datei/viewer.md`.
//!
//! `driven-*` marker classes on neutral `div`/`span`, never `tei-*` and
//! never `data-*`, on the same terms as the sequential printer's
//! `datei-table-*`: the behaviour projection must not reach the grid's own
//! chrome. A cell's content is painted by the shared
//! [`paint_cell_value`], so value parts, `id`-uniqueness and Layer-2
//! element CSS behave inside a driven cell exactly as anywhere else.

use std::collections::HashMap;
use std::sync::Arc;

use super::dt_printer::{join_references, DtRenderCtx};
use super::hidden::HiddenNames;
use super::milestone_stamp::NodeStamper;
use crate::ir::driven_grid::DrivenGridDef;
use crate::ir::driven_grid_read::{read_window, DrivenCell, DrivenWindow};
use crate::ir::error::IrError;
use crate::ir::image_viewer::trigger_context;
use crate::ir::types::NodeId;
use crate::prefix::{DRIVEN_CLASS, DRIVEN_PREFIX, DRIVEN_VAR_PREFIX};
use crate::processing::dom_generator_ir::{attr_escape, text_escape};
use crate::processing::dt_condition::{self, DtConditionEnv, DtGridBindings, DtNodeBindings};
use crate::processing::label_generator::RegexCache;
use crate::viewer::driven_reads::node_bindings_for;
use crate::viewer::dt_paint::{bands_paint_images, paint_cell_value, FiringPaint, PaintEnv, ReadCursor};
use crate::viewer::iiif_image::TriggerContext;
use crate::viewer::table_reads::NodeReads;
use crate::ReadHandle;

/// Render the grid cell of a `file_driven` view at `position_idx`.
///
/// A view with no driving file, or a position past its last window,
/// contributes nothing — the caller's cell renders empty
/// rather than the page erroring.
pub fn render_driven_grid(
    conn: &ReadHandle<'_>,
    def: &DrivenGridDef,
    position_idx: usize,
    ctx: &mut DtRenderCtx<'_>,
) -> Result<String, IrError> {
    let Some(window) = read_window(conn, ctx.view_id, position_idx)? else {
        return Ok(String::new());
    };

    // Neither fact exists on a driven grid: a window spans every
    // witness, so there is no one chunk and no one file. Both are
    // absent rather than guessed, so a condition naming either reads
    // false — the same rule as a unit-scoped table cell.
    let env = DtConditionEnv {
        chunk_index: None,
        file_name: None,
        params: Arc::clone(&ctx.params.0),
    };

    let (bindings, spans) = node_bindings_for(conn, def, &window)?;
    let mut stamper = NodeStamper::new(ctx.view_id);
    stamper.cover(
        spans
            .iter()
            .map(|&(file, doc_order, subtree_end)| (file, doc_order, subtree_end + 1)),
    );
    let mut nodes = NodeReads::new(conn, ctx.view_id, stamper, ctx.realisation)?;
    // A first painting records the node reads, over a copy of the page's ids so both paintings
    // ask the same; the store answers them; the second painting claims the page's ids.
    let ids = ctx.emitted_ids.clone();
    let mut record = ReadCursor::record();
    paint_window(conn, def, &window, &env, &bindings, ctx, &mut record)?;
    *ctx.emitted_ids = ids;
    let mut answers = nodes.answer(conn, record.into_reads(), ctx.links)?;
    join_references(conn, ctx.references, &mut answers)?;
    paint_window(conn, def, &window, &env, &bindings, ctx, &mut ReadCursor::replay(answers))
}

fn paint_window(
    conn: &ReadHandle<'_>,
    def: &DrivenGridDef,
    window: &DrivenWindow,
    env: &DtConditionEnv,
    bindings: &HashMap<NodeId, DtNodeBindings>,
    ctx: &mut DtRenderCtx<'_>,
    reads: &mut ReadCursor,
) -> Result<String, IrError> {
    let compiled_bands: Vec<_> = def
        .bands
        .iter()
        .map(|band| {
            (
                dt_condition::compile(&band.guard),
                band.cells
                    .iter()
                    .map(|c| dt_condition::compile(&c.condition))
                    .collect::<Vec<_>>(),
                band.default_cell.as_ref().map(|c| dt_condition::compile(&c.condition)),
            )
        })
        .collect();

    // The raw selection, for membership only: canonical order matters to
    // the links, not to marking.
    let hidden = HiddenNames::from_query_map(&ctx.params.0, "hide");
    // 1-based rank of each visible column among the visible ones; `None`
    // marks a hidden column. The visible count is the last rank given.
    let mut ranks: Vec<Option<usize>> = Vec::with_capacity(window.columns.len());
    let mut visible_count = 0_usize;
    for column in &window.columns {
        if hidden.contains(&column.col_id) {
            ranks.push(None);
        } else {
            visible_count += 1;
            ranks.push(Some(visible_count));
        }
    }

    let window_attr = attr_escape(&window.window_id);
    let mut out = format!(
        "<div class=\"{DRIVEN_CLASS}\" data-window=\"{window_attr}\" \
         style=\"{DRIVEN_VAR_PREFIX}columns: {visible_count}\">"
    );

    // One heading per column, hidden ones marked, so the heading row and
    // the body line up. Not a band: a heading belongs to the columns,
    // not to an alignment. One generator per window — it is view
    // configuration, the same for every column.
    let generator = crate::ir::driven_grid_read::heading_generator(conn, ctx.view_id)?;
    out.push_str(&format!("<div class=\"{DRIVEN_PREFIX}head\">"));
    for (column, rank) in window.columns.iter().zip(&ranks) {
        let col_id = &column.col_id;
        let label = crate::ir::driven_grid_read::column_label(conn, ctx.view_id, col_id, &generator)?
            .unwrap_or_else(|| col_id.clone());
        let col_attr = attr_escape(col_id);
        out.push_str(&format!("<span class=\"{DRIVEN_PREFIX}col-head\" data-column=\"{col_attr}\""));
        push_hidden_marker(&mut out, *rank);
        out.push_str(&format!(">{}</span>", text_escape(&label)));
    }
    out.push_str("</div>");

    // One regex cache for the window: an `attribute_ref` part's
    // pattern is configuration, so it compiles once.
    let mut regex_cache = RegexCache::new();
    let triggers = if bands_paint_images(def) {
        trigger_context(conn, ctx.view_id)?
    } else {
        TriggerContext::default()
    };
    // Per row *definition*, across every declared row it paints —
    // the counter a `counter` value part reads.
    let mut per_def_counters = vec![0_u32; def.bands.len()];
    // One run of cells per column, filled band by band and emitted
    // column by column.
    let mut column_runs = vec![String::new(); window.columns.len()];

    for alignment in &window.alignments {
        for (def_idx, band_def) in def.bands.iter().enumerate() {
            let (row_condition, cell_conditions, default_condition) = &compiled_bands[def_idx];
            let columns: Vec<(String, Option<DtNodeBindings>)> = alignment
                .cells
                .iter()
                .map(|c| (c.col_id.clone(), c.node_id.and_then(|id| bindings.get(&id).cloned())))
                .collect();
            let row_grid = DtGridBindings {
                // A band spans every column, so `column.*` is as
                // unanswerable here as `node.*` — left unbound
                // rather than sentinelled. `colName(…)` is how a
                // guard reaches into the alignment instead.
                column: None,
                alignment_id: Some(alignment.alignment_id.clone()),
                alignment_index: alignment.alignment_idx,
                window_id: window.window_id.clone(),
                alignment_type: alignment.alignment_type.clone(),
                alignment_kind: alignment.alignment_kind.clone(),
                columns: columns.clone(),
                ..Default::default()
            };
            // No node bindings at row level: a row spans every
            // column, so there is no single node.
            if !row_condition.eval_in_grid(env, None, Some(&row_grid)) {
                continue;
            }
            per_def_counters[def_idx] += 1;
            let counter = per_def_counters[def_idx];

            let row_paint = RowPaint {
                def: band_def,
                conditions: cell_conditions,
                default_condition,
                token: band_def.name.clone(),
                row_id: &alignment.alignment_id,
                row_idx: alignment.alignment_idx,
                alignment_type: alignment.alignment_type.as_deref(),
                alignment_kind: &alignment.alignment_kind,
                columns: &columns,
                window_id: &window.window_id,
                counter,
                triggers: &triggers,
            };
            // Every column is painted, hidden ones included, so a reader
            // can show them without a round trip; their cells claim ids
            // in `emitted_ids` in column order. `columns` above holds
            // every cell of the alignment, so guards and cell conditions
            // see every column of the window, hidden or not.
            for (run, cell) in column_runs.iter_mut().zip(&alignment.cells) {
                run.push_str(&paint_cell(
                    cell,
                    &row_paint,
                    env,
                    bindings,
                    ctx,
                    &mut regex_cache,
                    &mut *reads,
                )?);
            }
        }
    }

    out.push_str(&format!("<div class=\"{DRIVEN_PREFIX}body\">"));
    for ((column, run), rank) in window.columns.iter().zip(&column_runs).zip(&ranks) {
        let col_attr = attr_escape(&column.col_id);
        out.push_str(&format!("<div class=\"{DRIVEN_PREFIX}col\" data-column=\"{col_attr}\""));
        push_rank_or_hidden(&mut out, *rank);
        out.push_str(&format!(">{run}</div>"));
    }
    out.push_str("</div></div>");
    Ok(out)
}

/// The attributes after `data-column` on a heading span: a hidden one
/// (no rank) carries a bare `hidden`, a visible one nothing.
fn push_hidden_marker(out: &mut String, rank: Option<usize>) {
    if rank.is_none() {
        out.push_str(" hidden");
    }
}

/// The attributes after `data-column` on a `datei-driven-col`: a hidden one
/// (no rank) carries a bare `hidden`, a visible one its 1-based rank among
/// the window's visible columns as `--datei-driven-col`.
fn push_rank_or_hidden(out: &mut String, rank: Option<usize>) {
    match rank {
        Some(rank) => out.push_str(&format!(" style=\"{DRIVEN_VAR_PREFIX}col: {rank}\"")),
        None => out.push_str(" hidden"),
    }
}

/// What every cell of one painted row shares — built once per row,
/// so [`paint_cell`] takes the row's context as one value rather than
/// six.
struct RowPaint<'a> {
    def: &'a crate::ir::driven_grid::DrivenBandDef,
    conditions: &'a [dt_condition::CompiledCondition],
    default_condition: &'a Option<dt_condition::CompiledCondition>,
    token: String,
    row_id: &'a str,
    row_idx: i64,
    window_id: &'a str,
    alignment_type: Option<&'a str>,
    alignment_kind: &'a str,
    /// Every column of this alignment, so a cell guard can ask what
    /// a *sibling* holds — which is how "print the first witness
    /// that has one" is expressed without new machinery.
    columns: &'a [(String, Option<DtNodeBindings>)],
    /// The `counter` value part's 1-based index for this row
    /// definition.
    counter: u32,
    /// The viewers an `iiif_image` part's links may target.
    triggers: &'a TriggerContext,
}

/// One cell of a window column, hidden or visible.
///
/// Always emitted, whatever happens inside it: the window's columns are
/// shared by every row, so a missing cell would shift the rest.
fn paint_cell(
    cell: &DrivenCell,
    row: &RowPaint<'_>,
    env: &DtConditionEnv,
    bindings: &HashMap<NodeId, DtNodeBindings>,
    ctx: &mut DtRenderCtx<'_>,
    regex_cache: &mut RegexCache,
    reads: &mut ReadCursor,
) -> Result<String, IrError> {
    let col_attr = attr_escape(&cell.col_id);
    let row_attr = attr_escape(row.row_id);
    // The cell carries its row's identity — band class and alignment —
    // because a column-major cell has no row wrapper to inherit it
    // from. Its column is addressed twice: by position within its band
    // (as the sequential printer scopes `datei-table-cell`) and by the axis id a
    // file-driven view styles by.
    let open = format!(
        "<span class=\"{cell_class} {band_class}-{token} {cell_class}-{token}-{}\" \
         data-alignment=\"{row_attr}\" data-column=\"{col_attr}\">",
        cell.col_idx + 1,
        token = row.token,
        cell_class = format_args!("{DRIVEN_PREFIX}cell"),
        band_class = format_args!("{DRIVEN_PREFIX}band"),
    );

    // A column this window does not declare, a declared absence, or a
    // pointer that did not resolve: all three have no node, and all
    // three paint the same empty cell. The distinction is a loader
    // concern, recorded in `driven_cell.unresolved_reason`; the reader
    // sees a gap either way.
    let Some(node_id) = cell.node_id else {
        return Ok(format!("{open}</span>"));
    };
    let Some(node) = bindings.get(&node_id) else {
        return Ok(format!("{open}</span>"));
    };

    let grid = DtGridBindings {
        column: Some((cell.col_id.clone(), cell.col_idx)),
        alignment_id: Some(row.row_id.to_string()),
        alignment_index: row.row_idx,
        window_id: row.window_id.to_string(),
        alignment_type: row.alignment_type.map(str::to_string),
        alignment_kind: row.alignment_kind.to_string(),
        // `node.*` answers for this cell's own node; the map answers
        // for its siblings. A fallback chain — paint here only if no
        // earlier column had one — needs both.
        columns: row.columns.to_vec(),
        ..Default::default()
    };

    // Which definition paints this column: its own entry when it has
    // one, the row's default otherwise. The axis length is the
    // driving file's, not the definition's, so most columns of most
    // rows fall through to the default — that is the ordinary case,
    // not a gap.
    let at = cell.col_idx as usize;
    let (Some(def_cell), Some(condition)) = (
        row.def.cells.get(at).or(row.def.default_cell.as_ref()),
        row.conditions.get(at).or(row.default_condition.as_ref()),
    ) else {
        // No entry and no default: the row paints only the columns it
        // names, and this is not one of them.
        return Ok(format!("{open}</span>"));
    };
    if !condition.eval_in_grid(env, Some(node), Some(&grid)) {
        return Ok(format!("{open}</span>"));
    }

    let paint = FiringPaint::default();
    let mut paint_env = PaintEnv::for_cell(
        Some(node_id),
        node,
        &paint,
        row.counter,
        &mut *ctx.emitted_ids,
        regex_cache,
        ctx.marks,
        row.triggers,
        reads,
    );
    let body = paint_cell_value(&mut paint_env, def_cell.value_json.as_deref())?;
    Ok(format!("{open}{body}</span>"))
}
