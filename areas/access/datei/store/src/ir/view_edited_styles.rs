//! Typed accessor over the `view_edited_styles` table.
//!
//! # Three-layer separation
//!
//! This module owns **Layer 2 (Edited CSS)** of the three-layer
//! separation. The table holds the **editable copy** of extracted CSS
//! — one row per variant card on the Elements tab. The module
//! deliberately knows nothing about Layer 1 (extracted CSS) or Layer 3
//! (applied/processed CSS):
//!
//! - It never reads the output-asset store.
//! - It never parses CSS. The one-way copy from extracted CSS lives in
//!   [`crate::ir::edited_css_seed`] (a pure CSS-text → rows shim that the orchestrator calls at
//!   view-creation / reseed time).
//! - The composer reads rows out via [`list_for_view`] only — it does not depend on internal column
//!   shapes beyond the public [`EditedStyle`] struct.
//!
//! See `docs/architecture/css-layers.md` for the full model.
//!
//! # Wire format
//!
//! - `id` is an autoincrement primary key used as the stable identifier for a variant card across
//!   the lifetime of the view.
//! - `view_id → views.id` is `ON DELETE CASCADE`; cards are owned by their view.
//! - `element` is the bare TEI element name (e.g. `head`, `p`). It is the join key the composer
//!   uses when emitting CSS for an element.
//! - `selector` is the precomputed CSS selector, e.g. `tei-head[data-type="main"]::before`. The
//!   composer emits it verbatim — no further escaping is applied. When a row also carries a
//!   `label_generator`, the selector is evaluated by `src/processing/selector_match.rs` (bounded
//!   subset) to decide which nodes get a `RenderEvent::LabelInsert`.
//! - `order_idx` controls the order of rules emitted for a given `(view_id, element)` group. The
//!   composer reads rows ordered by `(element, order_idx)`. Reorder operations swap `order_idx`
//!   values between two siblings.
//! - `css_body` is the free-text declarations block (without the surrounding `{}`). It is stored
//!   verbatim; validation happens at the handler boundary. May be empty — a row that only injects a
//!   label carries `css_body = ""`. The composer skips empty bodies.
//! - `label_generator` is an optional serialised [`LabelGenerator`] JSON blob. When present, the
//!   DOM emitter evaluates the row's selector against candidate nodes and emits a
//!   `RenderEvent::LabelInsert`. When NULL, the row is styling-only.
//!
//! Styling and label injection are independent: a single card can both
//! style an element and inject a computed label onto matching nodes.
//!
//! All mutators take a `&Connection` rather than a `LifecycleTx` so
//! they can compose into either a transaction or a direct write — the
//! composer's `bump_cache_generation` happens at the handler layer
//! where the broader save flow lives.
//!
//! See `src/ir/schema.rs` for the DDL.

pub use datei_core::ir::view_edited_styles::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::types::ViewId;
use crate::config::LabelGenerator;
use crate::prefix::{element_tag, SLOT_CLASS_PREFIX};

// ---------------------------------------------------------------
// Reads
// ---------------------------------------------------------------

/// All variant cards for a view, ordered by `(element, order_idx)`.
///
/// Used by the CSS composer to emit edited-layer rules grouped by
/// element. Empty result is normal for a fresh view.
pub fn list_for_view(conn: &Connection, view_id: ViewId) -> Result<Vec<EditedStyle>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT id, element, selector, order_idx, css_body, label_generator
         FROM view_edited_styles
         WHERE view_id = ?1
         ORDER BY element, order_idx, id",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], row_to_edited_style)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(map_row_err)?;
    Ok(rows)
}

/// Layer-2 rows in a view whose selector references
/// `datei-slot-{token}`, split by whether their slot scope can be
/// rewritten.
///
/// A slot-scoped rule names its slot only as text inside `selector` —
/// `view_edited_styles` has no `slot_id`, no foreign key and no index on
/// the token. This is the reader that recovers the link, so a slot
/// lifecycle change can reconcile the rules written against it.
///
/// The split matters to every caller:
///
/// * `rewritable` — [`SlotScope::Named`] rows, whose scope
///   [`crate::ir::selector_tokens::rewrite_variant_slot_scope`] can splice off or retarget.
/// * `refused` — [`SlotScope::Custom`] rows: the selector mentions the class somewhere the rewriter
///   does not model (inside `:not(...)`, mid-selector, or more than one slot token). These are
///   **never** acted on, only counted, so the operator can be told a rule was left alone rather
///   than having it silently rewritten or dropped.
///
/// `slot_name` is a slot name (a valid name per
/// [`crate::ir::page_setup::validate_name`]) without the
/// `datei-slot-` prefix.
pub fn rows_scoped_to(conn: &Connection, view_id: ViewId, slot_name: &str) -> Result<ScopedRows, IrError> {
    use crate::ir::selector_tokens::{extract_grid_slot_tokens, variant_slot_scope, SlotScope};

    // `extract_grid_slot_tokens` reports tokens WITH the prefix
    // (`datei-slot-body`); `SlotScope::Named` carries the bare name
    // (`body`). Compare on the prefixed form.
    let class_token = format!("{SLOT_CLASS_PREFIX}{slot_name}");

    let mut out = ScopedRows::default();
    for row in list_for_view(conn, view_id)? {
        if !extract_grid_slot_tokens(&row.selector).contains(&class_token) {
            continue;
        }
        match variant_slot_scope(&row.selector) {
            // Scoped to this very slot, canonically → rewritable.
            SlotScope::Named(name) if name == slot_name => out.rewritable.push(row),
            // Canonically scoped to a DIFFERENT slot while still
            // mentioning ours somewhere: the rewriter would retarget the
            // wrong token, so treat it as refused rather than guess.
            SlotScope::Named(_) => out.refused.push(row),
            SlotScope::Custom => out.refused.push(row),
            // Unreachable in practice: the token is present, so
            // `variant_slot_scope` cannot report `None` (it returns
            // `None` only when no `datei-slot-*` token exists at all).
            // Skipped rather than asserted — a reader must not panic on
            // operator-authored CSS.
            SlotScope::None => {}
        }
    }
    Ok(out)
}

/// How many Layer-2 rows are scoped to each of `tokens`, for a view.
///
/// A read failure is **not** collapsed to zero. These counts gate a
/// destructive confirmation: a surface told "no scoped rules" asks the
/// operator nothing and then keeps them silently, which is the outcome
/// the whole reconciliation exists to prevent. So the error propagates
/// and the caller decides — see the callers in `handlers.rs`, which
/// treat an unreadable count as "ask anyway" rather than "nothing to
/// ask about".
pub fn scoped_rule_counts(
    conn: &Connection,
    view_id: ViewId,
    tokens: &[String],
) -> Result<Vec<(usize, usize)>, IrError> {
    Ok(scoped_rule_counts_in(&list_for_view(conn, view_id)?, tokens))
}

/// Variant cards for a single `(view_id, element)` group, ordered by
/// `order_idx`. Used by the Elements-tab UI to render the card list.
pub fn list_for_element(conn: &Connection, view_id: ViewId, element: &str) -> Result<Vec<EditedStyle>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT id, element, selector, order_idx, css_body, label_generator
         FROM view_edited_styles
         WHERE view_id = ?1 AND element = ?2
         ORDER BY order_idx, id",
    )?;
    let rows = stmt
        .query_map(params![view_id.0, element], row_to_edited_style)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(map_row_err)?;
    Ok(rows)
}

/// Shared row → [`EditedStyle`] mapper used by every SELECT in this
/// module. Assumes the SELECT list is:
/// `id, element, selector, order_idx, css_body, label_generator`.
///
/// Deserialisation of `label_generator` is best-effort: a malformed
/// JSON blob would indicate schema corruption. We surface that as a
/// `rusqlite`-shaped error via `FromSqlConversionFailure` so the
/// caller's `?` on a query_map produces the same shape as any other
/// row-level failure.
fn row_to_edited_style(row: &rusqlite::Row<'_>) -> rusqlite::Result<EditedStyle> {
    use rusqlite::types::FromSqlError;

    let id: i64 = row.get(0)?;
    let element: String = row.get(1)?;
    let selector: String = row.get(2)?;
    let order_idx: i64 = row.get(3)?;
    let css_body: String = row.get(4)?;
    let lg_json: Option<String> = row.get(5)?;
    let label_generator = match lg_json {
        None => None,
        Some(s) => Some(serde_json::from_str::<LabelGenerator>(&s).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                5,
                rusqlite::types::Type::Text,
                Box::new(FromSqlError::Other(format!("view_edited_styles.label_generator: {e}").into())),
            )
        })?),
    };
    Ok(EditedStyle { id, element, selector, order_idx, css_body, label_generator })
}

/// Collapse a `rusqlite::Error` bubbling up out of `query_map` into
/// an `IrError`. `From<rusqlite::Error> for IrError` already exists
/// on the `Sqlite` variant so the collect returns the right shape;
/// this helper exists purely to keep call sites terse.
fn map_row_err(e: rusqlite::Error) -> IrError {
    IrError::from(e)
}

/// Return `true` iff the element as a whole is hidden in this view.
///
/// The element is considered hidden when at least one row exists for
/// `(view_id, element)` whose selector is exactly `tei-{element}` (no
/// attribute predicates, pseudo-elements, or additional classes) and
/// whose `css_body` parses to include a `display: none` declaration.
///
/// Scoped hide rules (e.g. `tei-note[data-place="foot"] { display: none; }`)
/// do NOT count — they hide a slice of the element, not the element
/// itself, and the Elements-tab visibility toggle must not clobber
/// them.
///
/// This is the derived-only view of the "hidden" toggle's semantics,
/// computed from the edited CSS rows rather than a persisted flag.
pub fn element_is_hidden(conn: &Connection, view_id: ViewId, element: &str) -> Result<bool, IrError> {
    let target_selector = element_tag(element);
    for row in list_for_element(conn, view_id, element)? {
        if row.selector.trim() != target_selector {
            continue;
        }
        if css_body_declares_display_none(&row.css_body) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Batched summary of every element that has at least one variant
/// card in the view: `(element, variant_count, display_hidden)`.
///
/// One SQL round trip regardless of the number of elements. Used by
/// `view_config_handler` to build the Elements-tab list without
/// looping [`list_for_element`] + [`element_is_hidden`] per element
/// (the pre-existing shape produced two DB queries per element and
/// dominated the view-config page load).
///
/// The `display_hidden` bit follows the same rule as
/// [`element_is_hidden`]: true iff at least one row for
/// `(view_id, element)` has selector exactly `tei-{element}` AND
/// declares `display: none` in its `css_body`. Scoped hide rules
/// (attribute predicates, pseudo-elements) do not count.
///
/// The `display: none` check is evaluated in SQL against the
/// concatenated body text via a case-insensitive `LIKE`, then
/// verified in Rust with the same declaration parser used by
/// [`element_is_hidden`] so the two functions agree byte-for-byte
/// on edge cases (e.g. `display :none;`, `display: none !important`).
pub fn element_summary_for_view(conn: &Connection, view_id: ViewId) -> Result<Vec<(String, usize, bool)>, IrError> {
    // Pull every row's `(element, selector, css_body)` once, then
    // fold in Rust. Grouping the `variant_count` in SQL would still
    // require a second pass over the same rows to compute
    // `display_hidden` accurately (SQL `LIKE '%display%none%'` is a
    // coarse approximation), so we do both aggregations in one Rust
    // loop over one prepared statement.
    let mut stmt = conn.prepare(
        "SELECT element, selector, css_body
         FROM view_edited_styles
         WHERE view_id = ?1
         ORDER BY element",
    )?;
    let rows = stmt
        .query_map(params![view_id.0], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(map_row_err)?;

    let mut out: Vec<(String, usize, bool)> = Vec::new();
    for (element, selector, css_body) in rows {
        let target = element_tag(&element);
        let hide = selector.trim() == target && css_body_declares_display_none(&css_body);
        match out.last_mut() {
            Some(entry) if entry.0 == element => {
                entry.1 += 1;
                entry.2 = entry.2 || hide;
            }
            _ => out.push((element, 1, hide)),
        }
    }
    Ok(out)
}

/// Total number of variant cards for a view (across all elements).
/// Used by the migration step to decide whether initial population
/// should run.
pub fn count_for_view(conn: &Connection, view_id: ViewId) -> Result<usize, IrError> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM view_edited_styles WHERE view_id = ?1",
        params![view_id.0],
        |r| r.get(0),
    )?;
    Ok(n as usize)
}

/// Highest `order_idx` currently in use for the `(view_id, element)`
/// group, or `-1` if no cards exist yet. Callers use
/// `max_order_for_element + 1` to append a new card at the tail.
pub fn max_order_for_element(conn: &Connection, view_id: ViewId, element: &str) -> Result<i64, IrError> {
    // COALESCE keeps the column an INTEGER even when no rows match;
    // -1 (rather than 0) so that "+ 1" yields 0 for the first card.
    let m: i64 = conn.query_row(
        "SELECT COALESCE(MAX(order_idx), -1)
         FROM view_edited_styles
         WHERE view_id = ?1 AND element = ?2",
        params![view_id.0, element],
        |r| r.get(0),
    )?;
    Ok(m)
}

/// Load a single card by `id`. Returns `NotFound` if no row matches.
pub fn fetch_by_id(conn: &Connection, id: i64) -> Result<EditedStyle, IrError> {
    let mut stmt = conn.prepare(
        "SELECT id, element, selector, order_idx, css_body, label_generator
         FROM view_edited_styles
         WHERE id = ?1",
    )?;
    let mut rows = stmt.query(params![id])?;
    match rows.next()? {
        Some(row) => row_to_edited_style(row).map_err(IrError::from),
        None => Err(IrError::NotFound(format!("view_edited_styles id={id} (fetch_by_id)"))),
    }
}
