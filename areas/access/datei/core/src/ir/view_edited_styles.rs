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
//! See `areas/access/datei/CONTEXT.md` (*Extracted, Edited and Applied CSS*) for the three layers.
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

use crate::config::LabelGenerator;
use crate::prefix::SLOT_CLASS_PREFIX;

/// One row from `view_edited_styles`.
///
/// `view_id` is not carried on the struct because callers always have
/// it in context (it is the key to [`list_for_view`] /
/// [`list_for_element`]).
///
/// Note: this struct does not derive `PartialEq`/`Eq` because
/// `LabelGenerator` does not implement them. Tests compare the
/// fields they care about explicitly.
#[derive(Debug, Clone)]
pub struct EditedStyle {
    pub id: i64,
    pub element: String,
    pub selector: String,
    pub order_idx: i64,
    pub css_body: String,
    /// Optional label generator. When `Some`, the DOM emitter
    /// evaluates the row's selector to decide which nodes get a
    /// `RenderEvent::LabelInsert`. When `None`, the row is
    /// styling-only.
    pub label_generator: Option<LabelGenerator>,
}

/// The Layer-2 rows scoped to one slot token, split by whether their
/// scope can be rewritten. Returned by [`rows_scoped_to`].
#[derive(Debug, Default)]
pub struct ScopedRows {
    /// Rows whose slot scope the rewriter understands and can change.
    pub rewritable: Vec<EditedStyle>,
    /// Rows referencing the token in a shape the rewriter refuses.
    /// Reported to the operator, never modified.
    pub refused: Vec<EditedStyle>,
}

/// [`scoped_rule_counts`] over rows the caller has already loaded.
///
/// The count a confirmation surface needs before the operator decides:
/// deleting a slot with no scoped rules asks no question, so the GUI
/// must know the number up front rather than discovering it afterwards.
///
/// Returns `(rewritable, refused)` per token, in the order given —
/// counted the same way [`rows_scoped_to`] splits them, so the two
/// cannot disagree about what a surface promises and what happens.
pub fn scoped_rule_counts_in(rows: &[EditedStyle], tokens: &[String]) -> Vec<(usize, usize)> {
    use crate::ir::selector_tokens::{extract_grid_slot_tokens, variant_slot_scope, SlotScope};

    let mut counts = vec![(0_usize, 0_usize); tokens.len()];
    for row in rows {
        let present = extract_grid_slot_tokens(&row.selector);
        if present.is_empty() {
            continue;
        }
        let scope = variant_slot_scope(&row.selector);
        for (i, token) in tokens.iter().enumerate() {
            if !present.contains(&format!("{SLOT_CLASS_PREFIX}{token}")) {
                continue;
            }
            match &scope {
                SlotScope::Named(name) if name == token => counts[i].0 += 1,
                SlotScope::Named(_) | SlotScope::Custom => counts[i].1 += 1,
                SlotScope::None => {}
            }
        }
    }
    counts
}

/// Return `true` iff `css_body` contains at least one `display: none`
/// declaration. Other declarations in the same body are ignored —
/// this deliberately admits customised rows (e.g.
/// `display: none; color: red;`) as "hiding", so the Elements-tab
/// state remains consistent with what the browser renders.
///
/// Parses declarations by splitting on `;` and inspecting the
/// `property: value` pair. Case-insensitive.
pub fn css_body_declares_display_none(css_body: &str) -> bool {
    for decl in css_body.split(';') {
        let (prop, val) = match decl.split_once(':') {
            Some((p, v)) => (p.trim(), v.trim()),
            None => continue,
        };
        if prop.eq_ignore_ascii_case("display") && val.eq_ignore_ascii_case("none") {
            return true;
        }
    }
    false
}
