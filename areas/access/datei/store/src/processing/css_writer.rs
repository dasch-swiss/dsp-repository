//! CSS generation from ODD outputRendition elements
//!
//! Generates scoped CSS rules from processing model specifications.

use std::fmt::Write;

pub use datei_core::processing::css_writer::*;

use crate::ir::error::IrError;
use crate::ir::types::ViewId;
use crate::ir::{dt_tables, page_setup, view_config, view_edited_styles};
use crate::prefix::{GRID_CLASS, TABLE_PREFIX};

/// Compose the final styles.css from the structural-default block and the
/// per-view edited-styles layer.
///
/// The composition is intentionally minimal:
///
///   1. **Structural default block** — emitted verbatim from `default_css`. This is the floor
///      produced by [`generate_structural_default_css`] and contains the structural-baseline rules
///      every TEI render needs (display, box model, etc.). The floor emits **no** `display: none`
///      rules for tag names — per-element visibility is Layer-2 only.
///   2. **Edited-styles layer** — read from `view_edited_styles` via
///      [`view_edited_styles::list_for_view`] in `(element, order_idx)` order and emitted as
///      `selector { css_body }` blocks. The body is stored verbatim from the editor and is **not**
///      re-parsed or re-formatted here; only newline/spacing between rules is normalised.
///
/// There is **no Layer-3 visibility-override pass**. The Elements-tab
/// visibility toggle inserts or deletes a `tei-{name} { display: none; }`
/// row in `view_edited_styles`; the cascade suffices, no `!important`
/// is needed. See `areas/access/datei/CONTEXT.md` (*Extracted, Edited and Applied CSS*).
pub fn compose_styles_css(conn: &rusqlite::Connection, view_id: ViewId, default_css: &str) -> Result<String, IrError> {
    let mut out = String::new();

    // Layer 1: structural-default block emitted verbatim. Trailing
    // newline ensures the edited-styles layer starts on its own line
    // regardless of whether `default_css` ends with one.
    out.push_str(default_css);
    if !out.ends_with('\n') {
        out.push('\n');
    }

    // Grid-container block. Emitted only when the view has a
    // `page_setup_grids` row. Derived from `page_setup_grids` +
    // `page_setup_grid_items`; does NOT read Layer 1 (extracted) or Layer 2.
    if let Some(block) = compose_grid_container_css(conn, view_id)? {
        out.push('\n');
        out.push_str(&block);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }

    // Derived default highlight rule. Same kind of citizen as the grid
    // block above: emitted by the composer, not a configured Layer-2
    // row. Emitted before Layer 2 so an operator's rule composes after
    // it; see `compose_highlight_css` on why that alone is not enough.
    out.push('\n');
    out.push_str(HIGHLIGHT_CSS);

    // An assigned table that matched nothing in a chunk emits an inert
    // `.datei-table-empty` marker (see `dt_printer::render_table_cell`). Hide it by
    // default here — in the composed stylesheet both the presenter and the
    // Configurator (dsp-incubator) load — so production shows nothing. The
    // Configurator's inspect overlay reveals it; that reveal must out-
    // specify this rule, so this is a bare tag-less class at (0,1,0) and
    // the reveal qualifies it with `.dt-inspect` at (0,2,0).
    out.push('\n');
    out.push_str(DT_EMPTY_HIDE_CSS);

    // DaTEI Table part styles, derived from the view's table
    // definitions. Emitted before Layer 2 so an Elements-tab rule for a
    // TEI element inside a painted cell composes after it. The marker
    // comment is unconditional — the rules are not, and
    // `is_composed_by_current_writer` needs something it can always
    // look for.
    out.push('\n');
    out.push_str(DT_WRITER_MARKER);
    out.push('\n');
    if let Some(block) = compose_dt_css(conn, view_id)? {
        out.push_str(&block);
    }

    // Layer 2: edited-styles rows in (element, order_idx) order.
    let rows = view_edited_styles::list_for_view(conn, view_id)?;
    if !rows.is_empty() {
        out.push('\n');
        for row in rows {
            // Emit `selector { css_body }`. The body is preserved
            // verbatim — no formatting, indenting, or rewriting — but
            // we do strip a trailing newline so the brace lands on a
            // predictable column.
            let body_trimmed = row.css_body.trim_end_matches('\n');
            writeln!(out, "{} {{ {} }}", row.selector, body_trimmed).unwrap();
        }
    }

    // Operator column-control CSS, appended verbatim after Layer 2 so it
    // wins the cascade. The marker is unconditional; the text is not.
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(COLUMN_CONTROL_WRITER_MARKER);
    out.push('\n');
    if let Some(css) = view_config::resolve_column_control_css(conn, view_id)? {
        out.push_str(&css);
        if !css.ends_with('\n') {
            out.push('\n');
        }
    }

    Ok(out)
}

/// Compose the grid-container CSS block for `view_id`.
///
/// Returns `Some(css)` when the view has a `page_setup_grids` row
/// (i.e. `page_setup::get_grid` returns `Some`), and `None`
/// otherwise. The block is a single rule:
///
/// ```css
/// .datei-grid {
///     display: grid;
///     grid-template-columns: repeat(12, 1fr);
/// }
/// ```
///
/// The composed CSS carries nothing about rows or individual cells.
/// Rows and cells are structural HTML wrappers with inline
/// `grid-row` / `grid-column` styles emitted at render time by
/// `src/viewer/render_chunk.rs`; this composer only sets up the 12-col
/// subgrid at the outer container.
///
/// Reads:
///   - `page_setup_grids` (presence marker only)
///
/// Does NOT read Layer 1 (extracted CSS) or Layer 2
/// (`view_edited_styles`). The three-layer invariant is preserved.
pub fn compose_grid_container_css(conn: &rusqlite::Connection, view_id: ViewId) -> Result<Option<String>, IrError> {
    if page_setup::get_grid(conn, view_id)?.is_none() {
        return Ok(None);
    }
    Ok(Some(format!(
        ".{GRID_CLASS} {{\n    display: grid;\n    grid-template-columns: repeat(12, 1fr);\n}}\n"
    )))
}

/// Compose the DaTEI Table part-style block for `view_id`.
///
/// Returns `Some(css)` when the view has at least one table definition
/// carrying styles, `None` otherwise. One rule per styled part, in
/// definition order:
///
/// ```css
/// :where(.datei-table-verses) { margin-block: 1em; }
/// :where(.datei-table-row-verse) { display: block; }
/// :where(.datei-table-cell-verse-2) { border-bottom: 1px solid; }
/// ```
///
/// Selectors are wrapped in `:where()` for the same reason the
/// highlight block is (see [`HIGHLIGHT_CSS`]): a bare class is (0,1,0)
/// and would beat the `tei-{element}` selectors (0,0,1) that Layer 2 is
/// overwhelmingly made of, so an operator restyling a TEI element
/// inside a painted cell would lose to the part style. Zero specificity
/// keeps the parts stylable *and* overridable.
///
/// Style values come from each part's `style_json` — a flat
/// `{property: value}` map, plus an optional `raw` string of
/// declarations for anything the map does not cover. A property whose
/// value is empty is skipped, so a cleared field emits nothing rather
/// than an invalid declaration.
///
/// Declarations that could leave their rule are dropped, not escaped:
/// a property that is not a CSS ident, or a value or `raw` segment
/// carrying `{`, `}`, `@`, `<`, `>` or a comment marker, would end the
/// composer's block early and inject a rule at stylesheet top level —
/// outside the `:where()` wrapper, so ahead of everything an operator
/// could write to override it. The composed asset is served to public
/// readers, so this is enforced here rather than trusted to the
/// authoring surface. [`crate::processing::css_writer::css_declaration_is_safe`]
/// is the shared predicate the save-time validator applies to the same
/// blobs, so a rejected style never reaches storage in the first place
/// and this pass is the belt to that braces.
///
/// Reads `dt_tables` / `dt_rows` / `dt_cells` (configuration state).
/// Does NOT read Layer 1 (extracted CSS) or Layer 2
/// (`view_edited_styles`). The three-layer invariant is preserved.
pub fn compose_dt_css(conn: &rusqlite::Connection, view_id: ViewId) -> Result<Option<String>, IrError> {
    let mut out = String::new();
    for table in dt_tables::list_tables(conn, view_id)? {
        let Some(def) = dt_tables::get_definition(conn, table.id)? else {
            continue;
        };
        push_dt_rule(&mut out, &format!("{TABLE_PREFIX}{}", def.name), def.style_json.as_deref());
        for row in &def.rows {
            push_dt_rule(&mut out, &format!("{TABLE_PREFIX}row-{}", row.name), row.style_json.as_deref());
            for (i, cell) in row.cells.iter().enumerate() {
                push_dt_rule(
                    &mut out,
                    &format!("{TABLE_PREFIX}cell-{}-{}", row.name, i + 1),
                    cell.style_json.as_deref(),
                );
            }
        }
    }
    if out.is_empty() {
        return Ok(None);
    }
    Ok(Some(out))
}
