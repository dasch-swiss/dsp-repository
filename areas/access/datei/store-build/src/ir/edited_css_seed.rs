//! The writes of `ir/edited_css_seed`; its reads are `datei_store`'s.

pub use datei_store::ir::edited_css_seed::*;
use rusqlite::Connection;

use crate::ir::error::IrError;
use crate::ir::types::ViewId;
use crate::ir::view_edited_styles;
use crate::prefix::{
    element_tag, DRIVEN_CLASS, DRIVEN_PREFIX, DRIVEN_VAR_PREFIX, LINK_CONTENT_CLASS, LINK_POPOVER_CLASS,
    LINK_TRIGGER_CLASS,
};

pub fn copy_from_css(conn: &Connection, view_id: ViewId, css_text: &str) -> Result<(), IrError> {
    if view_edited_styles::count_for_view(conn, view_id)? > 0 {
        return Err(IrError::Invariant(
            "edited_css_seed::copy_from_css called on a view that already \
             has rows in view_edited_styles. Callers must wipe with \
             view_edited_styles::delete_all_for_view first. \
             Silent no-op was the cause of the original seed regression.",
        ));
    }

    // The existence sets, fetched once — two queries for the whole seed rather
    // than one per variant. Deliberately after the guard above: the
    // already-seeded error path must not pay for them.
    let elements = super::query::occurring_element_names(conn, view_id)?;
    let triples = super::query::occurring_attr_triples(conn, view_id)?;

    let mut order_idx_for: std::collections::HashMap<String, i64> = std::collections::HashMap::new();

    for (selector, body) in crate::processing::css_parser::parse_css_to_ordered_rules(css_text) {
        let element_name = match crate::processing::css_parser::selector_to_element_name(&selector) {
            Some(n) => n,
            None => continue,
        };
        let base_name = bucket_for_element_name(&element_name);

        // Presets come from the project's ODD, which describes the whole
        // edition; this view binds a subset of files, so a rule can target
        // something the view never contains. Skip those rather than seed a
        // variant that cannot render.
        if should_filter(&selector, &base_name, &elements, &triples) {
            continue;
        }

        // A rule whose every declaration was dropped has nothing to seed.
        let seeded = crate::processing::css_root_url::seed_body(&selector, &body);
        if seeded.is_empty() && !body.trim().is_empty() {
            continue;
        }
        let body = seeded;
        let next_idx = order_idx_for.entry(base_name.clone()).or_insert(0);
        view_edited_styles::insert(conn, view_id, &base_name, &selector, *next_idx, &body, None)?;
        *next_idx += 1;
    }

    Ok(())
}

/// Seed the "hide by preset" rows for `view_id` in `view_edited_styles`.
///
/// The seed set is the union of:
///
/// 1. The private [`HIDDEN_BY_DEFAULT_ELEMENTS`] list (TEI metadata: `<teiHeader>` and friends).
///    Each name yields exactly one `tei-{name} { display: none; }` row (unless an equivalent row
///    already exists — see [`hide_row_exists`]).
/// 2. `<model behaviour="omit">` rows of `model`, the merged processing model of the view's ODDs,
///    via [`omit_hide_rows_from_model`]. The rule is:
///
///    - Bare (no predicate) omit model → seed the unqualified `tei-{name} { display: none; }` row.
///    - Convertible predicate (e.g. `@type='diplomatic'`) → seed a qualified hide row using the
///      selector produced by [`crate::odd::predicate_css::predicate_to_css_selector`].
///    - Unsupported/unevaluable predicate → seed **nothing** for that model. We intentionally do
///      not fall back to the bare selector, because that would hide an element the ODD only meant
///      to hide conditionally.
///
/// Names are lowercased on insert so the row keys match
/// `view_edited_styles.element`'s lowercase convention. Names that
/// fail [`is_valid_css_element_name`] (XPath constructs like
/// `node()`) are skipped.
///
/// This function is called from the orchestrator (`crate::pipeline`)
/// **after** `copy_from_css`, so any seeded row appears after the
/// extracted-CSS rows for the same element in cascade order.
pub fn seed_hidden_element_rows(
    conn: &Connection,
    model: &crate::core::ProcessingModel,
    view_id: ViewId,
) -> Result<(), IrError> {
    // Step 1: static hidden-by-default list. Each name always
    // produces the bare `tei-{name}` selector; we key the idempotence
    // guard on the bare shape via `hide_row_exists`.
    let mut seen_static: std::collections::HashSet<String> = std::collections::HashSet::new();
    for name in HIDDEN_BY_DEFAULT_ELEMENTS {
        let lc = name.to_lowercase();
        if !seen_static.insert(lc.clone()) {
            continue;
        }
        if !is_valid_css_element_name(&lc) {
            continue;
        }
        if hide_row_exists(conn, view_id, &lc)? {
            continue;
        }
        // COALESCE(MAX(order_idx), -1) + 1 == 0 for the empty case,
        // which is what we want for a fresh view.
        let next_idx = view_edited_styles::max_order_for_element(conn, view_id, &lc)? + 1;
        view_edited_styles::insert(conn, view_id, &lc, &element_tag(&lc), next_idx, "display: none;", None)?;
    }

    // Step 2: ODD-derived omit rows. Each pair carries an already-
    // lowercased element name and a pre-computed selector (bare or
    // qualified). `omit_hide_rows_from_model` deduplicates on `selector`.
    for (element_lc, selector) in omit_hide_rows_from_model(model) {
        if !is_valid_css_element_name(&element_lc) {
            continue;
        }
        if hide_row_exists_for_selector(conn, view_id, &element_lc, &selector)? {
            continue;
        }
        let next_idx = view_edited_styles::max_order_for_element(conn, view_id, &element_lc)? + 1;
        view_edited_styles::insert(conn, view_id, &element_lc, &selector, next_idx, "display: none;", None)?;
    }

    Ok(())
}

/// Seed the layout a file-driven view needs to read as one.
///
/// The driven printer emits neutral containers and no styling, on the
/// same terms as the sequential table printer: what a cell looks like
/// is the project's business. But a file-driven view is *defined* by its
/// columns standing side by side, and `datei-driven-cell` is a `span` — so
/// without a rule the witnesses stack vertically and the view reads
/// as broken rather than unstyled.
///
/// So the layout is seeded rather than built in: written as ordinary
/// Layer-2 rows the operator can see in the edited styles, edit, or
/// delete outright. That is the same contract every other preset
/// keeps — "no hidden styling mechanism: every preset produces
/// visible, editable results" — and the reason this is a seed and not
/// a line in `driven_printer.rs`.
///
/// The seeded rows are what line the columns up: `.datei-driven-col {
/// display: contents; }` hands every cell to the `.datei-driven-body` grid,
/// one rule pins each cell to the track named by its column's
/// `--datei-driven-col`, and `dense` placement fills each track from the top —
/// so the n-th cell of every column lands in the same grid row. How the
/// printer's `hidden` and `--datei-driven-col*` markup is consumed is in
/// `docs/src/datei/viewer.md`.
/// Changing the `.datei-driven-col` rule to `display: block;` makes each
/// column a block of its own, and the witnesses flow side by side
/// without lining up — the edit [`set_column_flow`] makes.
///
/// Idempotent: a view that already has a row for a selector keeps it,
/// so a re-load never overwrites an edit — and deleting the rows is a
/// supported outcome, not a broken state.
///
/// The rows surface among the edited styles like every other Layer-2
/// rule. They are grouped under [`FILE_DRIVEN_LAYOUT_GROUP`] rather than
/// a TEI element name, so the per-element listing — which lists elements the
/// corpus actually contains — does not claim them.
pub fn seed_file_driven_layout_rows(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    let driven = DRIVEN_CLASS;
    let body = format!("{DRIVEN_PREFIX}body");
    let cell = format!("{DRIVEN_PREFIX}cell");
    let col = format!("{DRIVEN_PREFIX}col");
    let head = format!("{DRIVEN_PREFIX}head");
    let col_head = format!("{DRIVEN_PREFIX}col-head");
    let columns_var = format!("{DRIVEN_VAR_PREFIX}columns");
    let col_var = format!("{DRIVEN_VAR_PREFIX}col");
    let rules: Vec<(String, String)> = vec![
        (
            format!(".{body}"),
            format!(
                "display: grid; \
                 grid-template-columns: repeat(var({columns_var}), minmax(0, 1fr)); \
                 grid-auto-flow: row dense; gap: 0 1.5rem; align-items: start;"
            ),
        ),
        // A long witness must not widen its column past its share —
        // as a cell when the columns line up, as a block when they
        // flow.
        (DRIVEN_COL_SELECTOR.to_string(), ColumnFlow::Aligned.css_body().to_string()),
        (format!(".{cell}"), "min-width: 0;".to_string()),
        (format!(".{driven}"), "display: flex; flex-direction: column;".to_string()),
        // One heading per window column, on equal tracks like the body.
        (
            format!(".{head}"),
            format!(
                "display: grid; \
                 grid-template-columns: repeat(var({columns_var}), minmax(0, 1fr)); \
                 gap: 0 1.5rem; position: sticky; top: 0; z-index: 1;"
            ),
        ),
        (
            format!(".{col_head}"),
            "min-width: 0; padding: 0.4rem 0; font-weight: 600; \
             border-bottom: 1px solid currentColor;"
                .to_string(),
        ),
        // Zero specificity, so any rule an operator writes for a band —
        // `.datei-driven-band-header { grid-column: 1 / -1; }` stretching a
        // header across the width — wins over the pinning.
        (
            format!(":where(.{col} > .{cell})"),
            format!("grid-column: var({col_var}, auto);"),
        ),
        // `!important` keeps an operator `display` rule on the column
        // (e.g. `.datei-driven .datei-driven-col { display: … }`) from
        // re-exposing a hidden column.
        (
            format!(".{col}[hidden], .{col_head}[hidden]"),
            "display: none !important;".to_string(),
        ),
    ];

    seed_group_rows(conn, view_id, FILE_DRIVEN_LAYOUT_GROUP, rules)
}

/// Seed the rules a view's reference links need to read as intended: an
/// arrow in a link that has no content of its own (an empty `<ptr/>`), the
/// popover trigger read as inline text with the browser's link look, the
/// popover below its trigger, and one popover entry per line.
///
/// Seeded rather than built in, as ordinary Layer-2 rows the operator can
/// edit or delete, on the terms of [`seed_file_driven_layout_rows`]. Every
/// selector sits in `:where()`, so any rule an operator writes for the same
/// markup (e.g. a sign of their own for an empty `ptr`) wins over the seed,
/// wherever it composes.
///
/// The trigger reset leaves `outline` alone: the focus indicator is the
/// browser's. The popover is anchored to its trigger, the implicit anchor
/// of a `popovertarget` invoker, and flips to the other side at the
/// viewport's edge.
pub fn seed_reference_link_rows(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    let rules = vec![
        (
            format!(":where(.{LINK_CONTENT_CLASS}:empty, .{LINK_TRIGGER_CLASS}:empty)::before"),
            r#"content: "→";"#.to_string(),
        ),
        (
            format!(":where(.{LINK_TRIGGER_CLASS})"),
            "font: inherit; text-align: inherit; background: none; border: 0; padding: 0; \
             color: LinkText; text-decoration: underline; cursor: pointer;"
                .to_string(),
        ),
        (
            format!(":where(.{LINK_POPOVER_CLASS})"),
            "margin: 0; position-area: block-end span-inline-end; \
             position-try-fallbacks: flip-block, flip-inline, flip-block flip-inline;"
                .to_string(),
        ),
        (format!(":where(.{LINK_POPOVER_CLASS} > a)"), "display: block;".to_string()),
    ];
    seed_group_rows(conn, view_id, REFERENCE_LINK_GROUP, rules)
}

/// Insert each `(selector, body)` rule under `group` that the view does not
/// already carry, in order after the group's existing rows.
///
/// A rule is matched by its selector alone, whatever its body, because an
/// edited one is still the operator's: a re-seed never overwrites an edit,
/// and a deleted rule stays deleted only until the next seed.
fn seed_group_rows(
    conn: &Connection,
    view_id: ViewId,
    group: &str,
    rules: Vec<(String, String)>,
) -> Result<(), IrError> {
    for (selector, body) in rules {
        if group_row_exists(conn, view_id, group, &selector)? {
            continue;
        }
        let next_idx = view_edited_styles::max_order_for_element(conn, view_id, group)? + 1;
        view_edited_styles::insert(conn, view_id, group, &selector, next_idx, &body, None)?;
    }
    Ok(())
}

/// Write the column flow into the view's `.datei-driven-col` rule — every
/// copy of it, so the cascade cannot keep an older one — or add the
/// rule when the operator deleted it.
pub fn set_column_flow(conn: &Connection, view_id: ViewId, flow: ColumnFlow) -> Result<(), IrError> {
    let updated = conn.execute(
        "UPDATE view_edited_styles SET css_body = ?4 \
         WHERE view_id = ?1 AND element = ?2 AND TRIM(selector) = ?3",
        rusqlite::params![
            view_id.0,
            FILE_DRIVEN_LAYOUT_GROUP,
            DRIVEN_COL_SELECTOR,
            flow.css_body()
        ],
    )?;
    if updated == 0 {
        let next_idx = view_edited_styles::max_order_for_element(conn, view_id, FILE_DRIVEN_LAYOUT_GROUP)? + 1;
        view_edited_styles::insert(
            conn,
            view_id,
            FILE_DRIVEN_LAYOUT_GROUP,
            DRIVEN_COL_SELECTOR,
            next_idx,
            flow.css_body(),
            None,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::core::Behaviour;
    use crate::ir::db::IrDbWrites;
    use crate::ir::lifecycle::IrDbLifecycle;
    use crate::ir::types::ViewId;
    use crate::ir::{view_edited_styles, IrDb};

    fn empty_model() -> crate::core::ProcessingModel {
        crate::core::ProcessingModel::new("empty".to_string())
    }

    fn open_db_with_view(slug: &str) -> (IrDb, ViewId, TempDir) {
        let tmp = TempDir::new().unwrap();
        let db_path = tmp.path().join("ir.sqlite");
        let mut db = IrDb::open(&db_path).unwrap();
        let view_id = db.ensure_view(slug).unwrap();
        (db, view_id, tmp)
    }

    #[test]
    fn body_is_exact_display_none_matches_canonical_shape() {
        assert!(body_is_exact_display_none("display: none;"));
        assert!(body_is_exact_display_none("display:none"));
        assert!(body_is_exact_display_none("  display: none  ;  "));
        assert!(body_is_exact_display_none("DISPLAY: NONE;"));

        // Extra properties → not the canonical shape.
        assert!(!body_is_exact_display_none("display: none; color: red;"));
        // Different value.
        assert!(!body_is_exact_display_none("display: block;"));
        // Wrong property.
        assert!(!body_is_exact_display_none("visibility: hidden;"));
        assert!(!body_is_exact_display_none(""));
    }

    #[test]
    fn seed_hidden_element_rows_inserts_metadata_rows() {
        let (mut db, view_id, _tmp) = open_db_with_view("v-seed-meta");
        db.with_lifecycle_tx(|tx| super::seed_hidden_element_rows(tx.conn(), &empty_model(), view_id))
            .unwrap();

        let rows = db
            .with_lifecycle_tx(|tx| view_edited_styles::list_for_element(tx.conn(), view_id, "teiheader"))
            .unwrap();
        assert_eq!(rows.len(), 1, "expected exactly one seeded row for teiheader; got {rows:?}");
        assert_eq!(rows[0].selector, "tei-teiheader");
        assert!(body_is_exact_display_none(&rows[0].css_body));
    }

    #[test]
    fn seed_hidden_element_rows_skips_milestones() {
        let (mut db, view_id, _tmp) = open_db_with_view("v-seed-mile");
        db.with_lifecycle_tx(|tx| super::seed_hidden_element_rows(tx.conn(), &empty_model(), view_id))
            .unwrap();

        for milestone in &["pb", "cb", "milestone", "fw", "lb"] {
            let rows = db
                .with_lifecycle_tx(|tx| view_edited_styles::list_for_element(tx.conn(), view_id, milestone))
                .unwrap();
            assert!(
                rows.is_empty(),
                "milestone {milestone} must not receive a hide row; got {rows:?}"
            );
        }
    }

    #[test]
    fn seed_hidden_element_rows_is_idempotent() {
        let (mut db, view_id, _tmp) = open_db_with_view("v-seed-idem");
        db.with_lifecycle_tx(|tx| super::seed_hidden_element_rows(tx.conn(), &empty_model(), view_id))
            .unwrap();
        db.with_lifecycle_tx(|tx| super::seed_hidden_element_rows(tx.conn(), &empty_model(), view_id))
            .unwrap();

        let rows = db
            .with_lifecycle_tx(|tx| view_edited_styles::list_for_element(tx.conn(), view_id, "teiheader"))
            .unwrap();
        assert_eq!(rows.len(), 1, "second seed must not create a duplicate hide row; got {rows:?}");
    }

    // -----------------------------------------------------------
    // Tests for the pure `omit_hide_rows_from_model` projection.
    // Each test constructs a `ProcessingModel` in memory rather than
    // materialising a view spec on disk.
    // -----------------------------------------------------------

    use crate::core::{ElementSpec, Model, ProcessingModel, SpecMode};

    fn model_with_omit(predicate: Option<&str>) -> Model {
        Model {
            behaviour: Behaviour::Omit,
            predicate: predicate.map(str::to_string),
            ..Model::default()
        }
    }

    fn model_with_inline(predicate: Option<&str>) -> Model {
        Model {
            behaviour: Behaviour::Inline,
            predicate: predicate.map(str::to_string),
            ..Model::default()
        }
    }

    fn processing_model_with(specs: Vec<(&str, Vec<Model>)>) -> ProcessingModel {
        let mut pm = ProcessingModel::new("test".to_string());
        for (ident, models) in specs {
            pm.element_specs.insert(
                ident.to_string(),
                ElementSpec { ident: ident.to_string(), mode: SpecMode::Change, models },
            );
        }
        pm
    }

    #[test]
    fn omit_hide_rows_bare_omit_yields_unqualified_selector() {
        let pm = processing_model_with(vec![("foo", vec![model_with_omit(None)])]);
        let rows = omit_hide_rows_from_model(&pm);
        assert_eq!(rows, vec![("foo".to_string(), "tei-foo".to_string())]);
    }

    #[test]
    fn omit_hide_rows_convertible_predicate_yields_qualified_selector() {
        let pm = processing_model_with(vec![("foo", vec![model_with_omit(Some("@type='diplomatic'"))])]);
        let rows = omit_hide_rows_from_model(&pm);
        assert_eq!(
            rows,
            vec![("foo".to_string(), r#"tei-foo[data-type="diplomatic"]"#.to_string())]
        );
        // Critically, the bare selector must NOT be present: this is
        // the whole point of the fix.
        assert!(
            !rows.iter().any(|(_, sel)| sel == "tei-foo"),
            "convertible predicate must not fall back to the bare selector"
        );
    }

    #[test]
    fn omit_hide_rows_unsupported_predicate_yields_nothing() {
        // `$parameters?dipl="off"` is not in the supported subset and
        // must be skipped completely.
        let pm = processing_model_with(vec![("foo", vec![model_with_omit(Some(r#"$parameters?dipl="off""#))])]);
        let rows = omit_hide_rows_from_model(&pm);
        assert!(
            rows.is_empty(),
            "unsupported predicate must produce zero hide rows; got {rows:?}"
        );
    }

    #[test]
    fn omit_hide_rows_w_regression_mirroring_ehkka_odd() {
        // Regression for ehkka.odd's `<w>` element: two models, both
        // with `$parameters?…` predicates, one omit, one inline.
        // Neither predicate is convertible → seeder must emit nothing
        // for `<w>`. The current bug would emit `tei-w { display: none; }`.
        let pm = processing_model_with(vec![(
            "w",
            vec![
                model_with_inline(Some(r#"$parameters?dipl="off" and @norm"#)),
                model_with_omit(Some(r#"$parameters?dipl="off" and ends-with(@xml:id, ".00")"#)),
                model_with_inline(Some("@xml:id")),
            ],
        )]);
        let rows = omit_hide_rows_from_model(&pm);
        assert!(
            rows.is_empty(),
            "ehkka.odd-shaped <w> spec must produce zero hide rows; got {rows:?}"
        );
    }

    #[test]
    fn omit_hide_rows_mixed_models_dedup_by_selector() {
        // Same element contributes one bare omit and one convertible
        // omit → both selectors emitted, deduped correctly.
        let pm = processing_model_with(vec![(
            "foo",
            vec![
                model_with_omit(None),
                model_with_omit(Some("@type='diplomatic'")),
                // Duplicate of the first bare omit — must be deduped.
                model_with_omit(None),
                // Duplicate of the qualified selector — must be deduped.
                model_with_omit(Some("@type='diplomatic'")),
            ],
        )]);
        let rows = omit_hide_rows_from_model(&pm);
        assert_eq!(
            rows,
            vec![
                ("foo".to_string(), "tei-foo".to_string()),
                ("foo".to_string(), r#"tei-foo[data-type="diplomatic"]"#.to_string()),
            ]
        );
    }

    #[test]
    fn omit_hide_rows_non_omit_models_are_ignored() {
        // Models with `behaviour != Omit` must not contribute rows,
        // even if their predicates are trivially convertible.
        let pm = processing_model_with(vec![(
            "foo",
            vec![model_with_inline(None), model_with_inline(Some("@type='diplomatic'"))],
        )]);
        let rows = omit_hide_rows_from_model(&pm);
        assert!(rows.is_empty(), "non-omit models must not seed hide rows; got {rows:?}");
    }

    #[test]
    fn omit_hide_rows_lowercases_element_names() {
        let pm = processing_model_with(vec![("TEI", vec![model_with_omit(None)])]);
        let rows = omit_hide_rows_from_model(&pm);
        assert_eq!(rows, vec![("tei".to_string(), "tei-tei".to_string())]);
    }

    #[test]
    fn omit_hide_rows_axis_predicate_is_skipped() {
        // Axis-style predicates are handled by
        // `element_predicate_to_selector` (which would produce a
        // combinator selector), but the strict
        // `predicate_to_css_selector` returns `None` for them. We
        // deliberately do not reuse the combinator form here for
        // `omit`: skipping is safer.
        let axis_pred = format!("{}{}bar", "parent", "::");
        let pm = processing_model_with(vec![("foo", vec![model_with_omit(Some(&axis_pred))])]);
        let rows = omit_hide_rows_from_model(&pm);
        assert!(rows.is_empty(), "axis-style predicate must be skipped; got {rows:?}");
    }
}
